use jellyflow::*;
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::*;
use std::cell::Cell;

fn topic() -> Node {
    Node::new("topic", CanvasPoint::default(), ()).with_fixed_size(CanvasSize::new(100., 60.))
}

#[test]
fn released_width_preserves_measured_height_in_fold_and_ghost_layouts() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(topic().with_fixed_width(120.));
    let child = graph.add_node(topic().with_branch_parent(root, 0));
    let leaf = graph.add_node(topic().with_branch_parent(child, 0));
    let mut view = CanvasView::new();
    let policy = MindmapPolicy::default().with_layout(MindmapLayout::TopDown);
    view.set_default_node_size(policy.default_card_size);
    view.sync_graph(&graph);
    view.set_node_geometry(
        &graph,
        root,
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(120., 80.)),
        None,
        MeasurementKind::Canonical,
    );
    graph.nodes.get_mut(&root).unwrap().sizing = NodeSizing::auto();
    view.sync_graph(&graph);
    assert_eq!(
        view.canonical_axis_measured_size(root),
        Some((None, Some(80.)))
    );
    view.set_view_collapsed(&graph, child, Some(true));
    let mut scratch = LayoutScratch::default();
    let fold = compact_view_for_fold(&graph, &view, &policy, root, &mut scratch).unwrap();
    assert_eq!(fold[&child].y - fold[&root].y, 80. + policy.spacing.ranksep);
    assert!(!fold.contains_key(&leaf));
    let preview = DropPreview::new(
        DropIntent::AsChild {
            parent: root,
            side: BranchSide::Auto,
        },
        Some(root),
        None,
    );
    let ghost = plan_ghost_slot(&graph, &view, &policy, &preview, &[], &mut scratch).unwrap();
    assert_eq!(
        ghost[&child].y - ghost[&root].y,
        80. + policy.spacing.ranksep
    );
}

#[test]
fn external_ghost_uses_host_sizing_and_origin() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(topic());
    let child = graph.add_node(topic().with_branch_parent(root, 0));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let preview = DropPreview::new(
        DropIntent::AsChild {
            parent: root,
            side: BranchSide::Auto,
        },
        Some(root),
        None,
    );
    let policy = MindmapPolicy::default().with_layout(MindmapLayout::Right);
    let mut scratch = LayoutScratch::default();
    let mut spec = PendingNodeSpec::new(child, CanvasSize::new(300., 300.));
    spec.sizing = NodeSizing::fixed_width(125.).with_fallback(CanvasSize::new(200., 55.));
    spec.origin = (0.5, 0.5);
    let actual = plan_ghost_slot_with_spec(
        &graph,
        &view,
        &policy,
        &preview,
        &[],
        Some(&spec),
        &mut scratch,
    )
    .unwrap();
    let default = plan_ghost_slot(&graph, &view, &policy, &preview, &[], &mut scratch).unwrap();
    assert_ne!(actual[&child], default[&child]);
    assert_eq!(actual.len(), 2);
    let id = NodeId::new();
    spec.id = id;
    let mut committed = graph.clone();
    committed.add_node(
        topic()
            .with_id(id)
            .with_branch_parent(root, 1)
            .with_fixed_size(CanvasSize::new(125., 55.))
            .with_origin(spec.origin),
    );
    let plan = plan_mindmap_command(
        &committed,
        &policy,
        &LayoutGeometry::default(),
        &mut scratch,
        &MindmapCommand::TidyAllForest {
            clear_manual_offsets: false,
            rebalance_wings: false,
        },
    )
    .unwrap();
    assert_eq!(actual[&child], plan.preview_positions[&child]);
}

#[test]
fn factory_insertion_is_one_receipt_and_one_undo_and_preserves_payload() {
    #[derive(Clone, Debug, PartialEq)]
    struct Payload(&'static str);

    let mut graph: Graph<Payload> = Graph::new();
    let root = graph.add_node(Node::new("root", CanvasPoint::default(), Payload("root")));
    let mut store = GraphStore::new(graph.clone());
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let id = NodeId::new();
    let hint = CanvasSize::new(140., 90.);
    let mut spec = PendingNodeSpec::new(id, hint);
    assert_eq!(spec.sizing, NodeSizing::auto());
    spec.sizing = NodeSizing::fixed_width(100.);
    let spec = spec.with_fallback_from_hint();
    assert_eq!(spec.sizing.fallback, Some(hint));
    let command = MindmapCommand::InsertChild {
        parent: root,
        new_node: spec.clone(),
        side: None,
    };
    let calls = Cell::new(0);
    let make = |pending: &PendingNodeSpec| {
        assert_eq!(pending, &spec);
        calls.set(calls.get() + 1);
        Node::new(
            "business.topic",
            CanvasPoint::new(-100., -100.),
            Payload("child"),
        )
    };
    let geometry = LayoutGeometry::from_view(&store, engine.view());
    let mut other_pane = CanvasEngine::default();
    let rejected = apply_mindmap_command_to_engine(
        &mut other_pane,
        &mut store,
        &MindmapPolicy::default(),
        &geometry,
        &mut LayoutScratch::default(),
        &command,
        make,
        false,
    )
    .unwrap();
    assert!(matches!(rejected.apply_outcome, ApplyOutcome::Rejected(_)));
    assert_eq!(store.graph(), &graph);
    let report = apply_mindmap_command_to_engine(
        &mut engine,
        &mut store,
        &MindmapPolicy::default(),
        &geometry,
        &mut LayoutScratch::default(),
        &command,
        make,
        false,
    )
    .unwrap();
    assert_eq!(calls.get(), 2);
    let receipts: Vec<_> = report.effects.committed_receipts().collect();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].delta.added_nodes, vec![id]);
    assert_eq!(report.next_selection, Some(id));
    assert_eq!(report.edit_target, Some(id));
    assert!(engine.view().selection().nodes.contains(&id));
    assert!(engine.is_spatially_synced_with(&store));
    let node = &store.graph().nodes[&id];
    assert_eq!(node.kind, "business.topic");
    assert_eq!(node.data, Payload("child"));
    assert_eq!(node.sizing, spec.sizing);
    assert_eq!(node.branch_parent, Some(root));
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(!store.can_undo());
}

#[test]
fn controlled_and_factory_container_drops_share_placement() {
    use ContainerDropPlacement::{ClampToRelease, PreserveProvidedPosition};
    let size = CanvasSize::new(400., 300.);
    let sizing = NodeSizing::fixed_width(100.).with_fallback(CanvasSize::new(200., 65.));
    let proposed = CanvasPoint::new(70., 85.);
    let clamped = CanvasPoint::new(300., 235.);
    for offset in [CanvasPoint::default(), CanvasPoint::new(1000., 500.)] {
        for (placement, supplied, expected) in [
            (ClampToRelease, proposed, clamped),
            (PreserveProvidedPosition, proposed, proposed),
            (
                PreserveProvidedPosition,
                CanvasPoint::new(f32::NAN, 0.),
                clamped,
            ),
        ] {
            let mut graph: Graph = Graph::new();
            let frame = graph.add_node(Node::container_frame(
                "frame",
                CanvasRect::new(CanvasPoint::default(), size),
                (),
            ));
            let mut store = GraphStore::new(graph);
            let mut engine = CanvasEngine::default();
            engine.sync(&store);
            if offset != CanvasPoint::default() {
                engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
                engine.apply_projected_scope_patch(
                    &store,
                    frame,
                    [(frame, offset)],
                    [(frame, CanvasRect::new(offset, size))],
                    [],
                    true,
                    false,
                );
            }
            let mut request = DropRequest::new(
                DropPreview::new(
                    DropIntent::InsideContainer { container: frame },
                    Some(frame),
                    Some(CanvasRect::new(offset, size)),
                ),
                vec![],
                vec![],
                CanvasPoint::default(),
                CanvasPoint::default(),
                Some("external".into()),
                ChangeBatch::default(),
            );
            request.drop_canvas_pos = Some(offset + CanvasPoint::new(380., 260.));
            let policy = MindmapPolicy::default().with_container_drop_placement(placement);
            let mut scratch = LayoutScratch::default();
            let id = NodeId::new();
            let mut spec = PendingNodeSpec::new(id, CanvasSize::new(256., 120.));
            spec.sizing = sizing;
            let preview = try_plan_external_mindmap_drop_with_position(
                &store,
                engine.view(),
                &request,
                &policy,
                &mut scratch,
                Some(spec),
                Some(supplied),
            )
            .unwrap()
            .unwrap();
            assert_eq!(preview.create_nodes[0].pos, expected);
            let (outcome, committed) = handle_mindmap_drop_detailed(
                &mut store,
                &policy,
                engine.view(),
                &mut scratch,
                request,
                |_, _| Ok(()),
                |_| {
                    let mut node = Node::new("external", supplied, ()).with_id(id);
                    node.sizing = sizing;
                    Some(node)
                },
            );
            assert!(
                matches!(outcome, DropCommitOutcome::Committed { .. }),
                "{outcome:?}"
            );
            let committed = committed.unwrap();
            assert_eq!(committed.create_nodes[0].pos, expected);
            assert_eq!(committed.projected_positions, preview.projected_positions);
            assert_eq!(store.graph().nodes[&id].pos, expected);
        }
    }
}

#[test]
fn document_planning_preserves_single_axis_measurement_from_sizes_from_view() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(topic().with_fixed_width(120.));
    let mut view = CanvasView::new();
    let policy = MindmapPolicy::default().with_layout(MindmapLayout::TopDown);
    view.set_default_node_size(policy.default_card_size);
    view.sync_graph(&graph);
    view.set_node_geometry(
        &graph,
        root,
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(120., 80.)),
        None,
        MeasurementKind::Canonical,
    );
    graph.nodes.get_mut(&root).unwrap().sizing = NodeSizing::auto();
    view.sync_graph(&graph);
    assert_eq!(
        view.canonical_axis_measured_size(root),
        Some((None, Some(80.)))
    );

    let geometry = LayoutGeometry::sizes_from_view(&view);
    assert_eq!(
        geometry
            .sizes_only()
            .resolve_node_size(root, graph.nodes[&root].sizing, policy.default_card_size)
            .height,
        80.
    );
    let child = NodeId::new();
    let command = MindmapCommand::InsertChild {
        parent: root,
        new_node: PendingNodeSpec::new(child, CanvasSize::new(100., 60.)),
        side: Some(BranchSide::Auto),
    };
    let mut scratch = LayoutScratch::default();
    let plan = plan_mindmap_command(&graph, &policy, &geometry, &mut scratch, &command).unwrap();
    let root_pos = plan
        .preview_positions
        .get(&root)
        .copied()
        .unwrap_or(graph.nodes[&root].pos);
    let child_pos = plan.preview_positions[&child];
    assert_eq!(child_pos.y - root_pos.y, 80. + policy.spacing.ranksep);
}
