use jellyflow::*;
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::*;

fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 60.))
}

fn tree() -> (GraphStore, NodeId, NodeId, NodeId) {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(0., 0.));
    let child = graph.add_node(
        card(30., 500.)
            .with_branch_parent(root, 0)
            .with_branch_side(BranchSide::Right),
    );
    let other = graph.add_node(card(450., 100.));
    (GraphStore::new(graph), root, child, other)
}

fn plan(store: &GraphStore, geometry: LayoutGeometry, command: MindmapCommand) -> MindmapPlan {
    plan_mindmap_command(
        store,
        &MindmapPolicy::default(),
        &geometry,
        &mut LayoutScratch::default(),
        &command,
    )
    .unwrap()
}

fn tidy(root: NodeId) -> MindmapCommand {
    MindmapCommand::TidySubtree {
        root,
        clear_manual_offsets: false,
        rebalance_wings: false,
    }
}

fn request(intent: DropIntent) -> DropRequest {
    DropRequest::new(
        DropPreview::new(intent, None, None),
        vec![],
        vec![],
        CanvasPoint::default(),
        CanvasPoint::default(),
        Some("card".into()),
        ChangeBatch::default(),
    )
}

#[test]
fn pane_plans_cannot_cross_panes_and_document_plans_obey_live_locks() {
    let (mut store, root, _, _) = tree();
    let mut owner = CanvasEngine::default();
    owner.sync(&store);
    let captured = plan(
        &store,
        LayoutGeometry::from_view(&store, owner.view()),
        tidy(root),
    );
    let doc = plan(&store, LayoutGeometry::default(), tidy(root));
    assert!(
        captured
            .changes
            .iter()
            .any(|c| matches!(c, GraphChange::MoveNodes(_)))
    );
    let before = DocumentStamp::of(&store);
    let mut other = owner.clone();
    for (policy, edit) in [
        (LayoutCoordinatePolicy::PersistentDocument, &captured),
        (LayoutCoordinatePolicy::ProjectedView, &captured),
        (LayoutCoordinatePolicy::ProjectedView, &doc),
    ] {
        other.set_layout_coordinate_policy(policy);
        let result = apply_mindmap_plan_to_engine(&mut other, &mut store, edit, false);
        assert!(matches!(result.apply_outcome, ApplyOutcome::Rejected(_)));
        assert_eq!(DocumentStamp::of(&store), before);
    }
    assert!(matches!(
        apply_mindmap_plan_to_engine(&mut owner, &mut store, &doc, false).apply_outcome,
        ApplyOutcome::Applied(_)
    ));
}

#[test]
fn clearing_a_projection_invalidates_a_projection_only_plan() {
    let (mut store, root, child, _) = tree();
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    engine.apply_projected_scope_patch(
        &store,
        root,
        [
            (root, CanvasPoint::new(1000., 0.)),
            (child, CanvasPoint::new(1500., 400.)),
        ],
        [],
        [],
        true,
        false,
    );
    let edit = plan(
        &store,
        LayoutGeometry::from_view(&store, engine.view()),
        tidy(root),
    );
    assert!(edit.changes.is_empty() && !edit.projected_positions.is_empty());
    engine.clear_projected_scope(&store, root, false);
    let before = DocumentStamp::of(&store);
    assert!(matches!(
        apply_mindmap_plan_to_engine(&mut engine, &mut store, &edit, true).apply_outcome,
        ApplyOutcome::Rejected(_)
    ));
    assert!(!engine.view().locks_node_coordinates(child));
    assert_eq!(
        engine.view().view_resting_pos(child),
        Some(store.node(child).unwrap().pos)
    );
    assert_eq!(DocumentStamp::of(&store), before);
}

#[test]
fn sync_and_fold_leave_an_unrelated_host_projection_intact() {
    let (store, root, _, other) = tree();
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    let pos = CanvasPoint::new(1200., 20.);
    engine.apply_projected_scope_patch(&store, other, [(other, pos)], [], [], true, false);
    let revision = engine.view().coordinate_lock_rev();
    let mut scratch = LayoutScratch::default();
    let policy = MindmapPolicy::default();
    for toggle in [false, true] {
        if toggle {
            assert!(
                toggle_fold_compacted(
                    &store,
                    &mut engine,
                    &policy,
                    &mut scratch,
                    root,
                    CompactionOptions::new(false)
                )
                .unwrap()
            );
        } else {
            assert!(
                !sync_fold_compaction(&store, &mut engine, &policy, &mut scratch, false).unwrap()
            );
        }
        assert_eq!(engine.view().coordinate_lock_rev(), revision);
        assert!(engine.view().locks_node_coordinates(other));
        assert_eq!(engine.view().view_resting_pos(other), Some(pos));
        assert!(
            !engine
                .view()
                .fold_compaction_overrides()
                .contains_key(&other)
        );
    }
}

#[test]
fn external_insert_fits_in_pane_space_and_creates_in_document_space() {
    let mut graph: Graph = Graph::new();
    let size = CanvasSize::new(400., 300.);
    let frame = graph.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::default(), size),
        (),
    ));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    let origin = CanvasPoint::new(1000., 300.);
    let release = CanvasPoint::new(1050., 350.);
    engine.apply_projected_scope_patch(
        &store,
        frame,
        [(frame, origin)],
        [(frame, CanvasRect::new(origin, size))],
        [],
        true,
        false,
    );
    let mut drop = request(DropIntent::InsideContainer { container: frame });
    drop.drop_canvas_pos = Some(release);
    let id = NodeId::new();
    let mut spec = PendingNodeSpec::new(id, CanvasSize::new(80., 60.));
    spec.extent = NodeExtent::Container;
    spec.sizing = NodeSizing::fixed_size(spec.size_hint);
    let edit = try_plan_external_mindmap_drop(
        &store,
        engine.view(),
        &drop,
        &MindmapPolicy::default(),
        &mut LayoutScratch::default(),
        Some(spec),
    )
    .unwrap()
    .unwrap();
    assert_eq!(edit.create_nodes[0].pos, CanvasPoint::new(50., 50.));
    assert_eq!(edit.projected_positions[&id], release);
    assert!(edit.projected_container_rects.is_empty());
    assert!(matches!(
        apply_mindmap_plan_to_engine(&mut engine, &mut store, &edit, false).apply_outcome,
        ApplyOutcome::Applied(_)
    ));
    assert_eq!(store.node(id).unwrap().pos, CanvasPoint::new(50., 50.));
    assert_eq!(engine.view().view_resting_pos(id), Some(release));
    assert!(engine.view().locks_node_coordinates(id));
    engine.clear_projected_scope(&store, frame, false);
    assert!(!engine.view().locks_node_coordinates(id));
}

#[test]
fn projected_drop_clamps_to_the_persisted_frame_or_rejects_before_commit() {
    let mut graph: Graph = Graph::new();
    let bounds = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(200., 150.));
    let frame = graph.add_node(Node::container_frame("frame", bounds, ()));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    let origin = CanvasPoint::new(1000., 0.);
    let projected = CanvasRect::new(origin, CanvasSize::new(500., 300.));
    engine.apply_projected_scope_patch(
        &store,
        frame,
        [(frame, origin)],
        [(frame, projected)],
        [],
        true,
        false,
    );
    let mut drop = request(DropIntent::InsideContainer { container: frame });
    let release = CanvasPoint::new(1300., 60.);
    drop.drop_canvas_pos = Some(release);
    for (width, anchor, expected) in [
        (201., 0., None),
        (80., 0., Some(120.)),
        (80., 0.5, Some(160.)),
    ] {
        let id = NodeId::new();
        let mut spec = PendingNodeSpec::new(id, CanvasSize::new(width, 60.));
        spec.extent = NodeExtent::Container;
        spec.origin = (anchor, 0.);
        spec.sizing = NodeSizing::fixed_size(spec.size_hint);
        let before = DocumentStamp::of(&store);
        let result = try_plan_external_mindmap_drop(
            &store,
            engine.view(),
            &drop,
            &MindmapPolicy::default(),
            &mut LayoutScratch::default(),
            Some(spec),
        );
        let Some(x) = expected else {
            assert!(matches!(
                result,
                Err(MindmapError::Invalid("layout exceeds node extent"))
            ));
            assert_eq!(DocumentStamp::of(&store), before);
            assert!(!store.can_undo());
            continue;
        };
        let plan = result.unwrap().unwrap();
        assert_eq!(plan.projected_positions[&id], release);
        assert_eq!(plan.create_nodes[0].pos, CanvasPoint::new(x, 60.));
        assert!(matches!(
            apply_mindmap_plan_to_engine(&mut engine, &mut store, &plan, false).apply_outcome,
            ApplyOutcome::Applied(_)
        ));
        let node = store.node(id).unwrap();
        assert!(bounds.contains_rect(node.bounds_checked(CanvasSize::new(80., 60.)).unwrap()));
        assert_eq!(engine.view().view_resting_pos(id), Some(release));
    }
}

#[test]
fn metadata_and_detachment_do_not_reset_projected_anchors() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(0., 0.));
    let child = graph.add_node(card(0., 0.).with_branch_parent(root, 0));
    let summary =
        graph.add_node(card(0., 0.).with_branch_summary(BranchSummary::new(root, [child])));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
    let pos = CanvasPoint::new(1600., 350.);
    engine.apply_projected_scope_patch(&store, root, [(summary, pos)], [], [], true, false);
    for cmd in [
        MindmapCommand::SetBranchConnector {
            node: summary,
            connector: Some(BranchConnectorStyle::new()),
        },
        MindmapCommand::DetachSummary { summary },
    ] {
        let edit = plan(
            &store,
            LayoutGeometry::from_view(&store, engine.view()),
            cmd,
        );
        assert_eq!(edit.preview_positions[&summary], pos);
        assert!(!edit.projected_positions.contains_key(&summary));
    }
}

#[test]
fn impact_uses_the_same_projected_before_positions_as_the_solver() {
    let (store, root, child, _) = tree();
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
    let start = CanvasPoint::new(10000., 500.);
    engine.apply_projected_scope_patch(
        &store,
        root,
        [(root, CanvasPoint::new(9700., 100.)), (child, start)],
        [],
        [],
        true,
        false,
    );
    let edit = plan(
        &store,
        LayoutGeometry::from_view(&store, engine.view()),
        MindmapCommand::ReflowOnSizeChange {
            changed_nodes: vec![child],
            anchor: Some(root),
        },
    );
    let impact = edit.reflow_impact(&store);
    assert_eq!(edit.displaced_nodes, 1);
    assert_eq!(edit.anchor_world_delta, CanvasPoint::default());
    assert_eq!(impact.moved_nodes, 1);
    assert_eq!(
        impact.max_displacement_px,
        (edit.preview_positions[&child] - start).length()
    );
    assert_eq!(impact.moved_unrelated_nodes, 0);
}

#[test]
fn root_insertion_avoids_projected_cards_and_collapsed_headers() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(0., 0.));
    let frame = graph.add_node(
        Node::container_frame(
            "frame",
            CanvasRect::new(CanvasPoint::default(), CanvasSize::new(200., 200.)),
            (),
        )
        .with_container_collapsed(true),
    );
    let mut geometry = LayoutGeometry::default();
    geometry
        .view_positions
        .insert(id, CanvasPoint::new(1000., 0.));
    geometry.view_container_rects.insert(
        frame,
        CanvasRect::new(CanvasPoint::new(1000., 60.), CanvasSize::new(200., 200.)),
    );
    let preview = DropPreview::new(
        DropIntent::InsertSibling {
            side: None,
            parent: None,
            before_node: None,
            after_node: None,
            sibling_order: 0,
            indicator_start: CanvasPoint::new(1000., 0.),
            indicator_end: CanvasPoint::new(1080., 0.),
        },
        None,
        None,
    );
    let size = CanvasSize::new(80., 60.);
    assert_eq!(
        root_drop_position(&graph, &preview, &geometry, size, size, 0.),
        Some(CanvasPoint::new(1000., 104.))
    );
}

#[test]
fn custom_regions_are_left_to_the_host_before_creating_a_card() {
    let (mut store, _, _, _) = tree();
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let drop = request(DropIntent::CustomRegion {
        region: DropRegionId(7),
        anchor: CanvasPoint::default(),
    });
    let policy = MindmapPolicy::default();
    let mut scratch = LayoutScratch::default();
    assert!(
        try_plan_external_mindmap_drop(
            &store,
            engine.view(),
            &drop,
            &policy,
            &mut scratch,
            Some(PendingNodeSpec::new(
                NodeId::new(),
                CanvasSize::new(80., 60.)
            ))
        )
        .unwrap()
        .is_none()
    );
    let (outcome, edit) = handle_mindmap_drop_detailed(
        &mut store,
        &policy,
        engine.view(),
        &mut scratch,
        drop,
        |_, _| panic!(),
        |_| panic!(),
    );
    assert!(matches!(outcome, DropCommitOutcome::Unhandled));
    assert!(edit.is_none());
}

#[test]
fn stationary_projected_sibling_does_not_count_as_unrelated_motion() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(0., 0.));
    let branch = graph.add_node(
        card(100., 0.)
            .with_branch_parent(root, 0)
            .with_branch_side(BranchSide::Right),
    );
    let leaf = graph.add_node(card(200., 0.).with_branch_parent(branch, 0));
    let sibling = graph.add_node(
        card(300., 400.)
            .with_branch_parent(root, 1)
            .with_branch_side(BranchSide::Left),
    );
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
    engine.apply_projected_scope_patch(
        &store,
        root,
        [(root, CanvasPoint::new(5000., 5000.))],
        [],
        [],
        true,
        false,
    );
    let solved = plan(
        &store,
        LayoutGeometry::from_view(&store, engine.view()),
        tidy(root),
    );
    let mut positions = solved.preview_positions;
    positions.get_mut(&leaf).unwrap().y += 20.;
    engine.apply_projected_scope_patch(&store, root, positions, [], [], true, false);
    let edit = plan(
        &store,
        LayoutGeometry::from_view(&store, engine.view()),
        MindmapCommand::ReflowOnSizeChange {
            changed_nodes: vec![leaf],
            anchor: Some(branch),
        },
    );
    assert_eq!(
        edit.preview_positions.get(&sibling),
        engine.view().view_resting_pos(sibling).as_ref()
    );
    let impact = edit.reflow_impact(&store);
    assert_eq!(impact.moved_nodes, 1);
    assert_eq!(impact.max_displacement_px, 20.);
    assert_eq!(impact.moved_unrelated_nodes, 0);
}

#[test]
fn projected_external_drop_rechecks_explicit_extent_in_document_space() {
    let mut graph: Graph = Graph::new();
    let size = CanvasSize::new(400., 300.);
    let frame = graph.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::default(), size),
        (),
    ));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    let origin = CanvasPoint::new(1000., 0.);
    engine.apply_projected_scope_patch(
        &store,
        frame,
        [(frame, origin)],
        [(frame, CanvasRect::new(origin, size))],
        [],
        true,
        false,
    );
    let release = CanvasPoint::new(1050., 50.);
    let mut drop = request(DropIntent::InsideContainer { container: frame });
    drop.drop_canvas_pos = Some(release);
    let mut spec = PendingNodeSpec::new(NodeId::new(), CanvasSize::new(80., 60.));
    spec.sizing = NodeSizing::fixed_size(spec.size_hint);
    spec.extent = NodeExtent::Rect(CanvasRect::new(release, spec.size_hint));
    let stamp = DocumentStamp::of(&store);
    let result = try_plan_external_mindmap_drop(
        &store,
        engine.view(),
        &drop,
        &MindmapPolicy::default(),
        &mut LayoutScratch::default(),
        Some(spec),
    );
    assert!(matches!(
        result,
        Err(MindmapError::Invalid("layout exceeds node extent"))
    ));
    assert_eq!(stamp, DocumentStamp::of(&store));
    assert!(!store.can_undo());
}
