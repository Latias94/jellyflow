use jellyflow::{
    BranchSide, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect,
    CanvasSize, CanvasView, ChildDropZoneMode, DragSubject, DropCommitOutcome, DropIntent,
    DropMergeMode, DropPolicy, DropPreview, ExternalDragInput, Graph, GraphChange, GraphSource,
    GraphStore, ModifiersState, Node, NodeExtent, NodeId, ViewPoint, ViewportTransform, ZoomRange,
    evaluate_drop_zone,
};

use super::support::{
    RecordingTarget, VIEWPORT, applied, card, drag_move, input_context, pointer, release,
    select_nodes, start_drag,
};

fn probe_drop(
    source: &impl GraphSource,
    view: &CanvasView,
    point: CanvasPoint,
    branch_excluded: &[NodeId],
    policy: DropPolicy,
) -> DropPreview {
    evaluate_drop_zone(
        source,
        view,
        point,
        DragSubject::External("excerpt"),
        &branch_excluded.iter().copied().collect(),
        &Default::default(),
        policy,
        ModifiersState::default(),
        view.viewport().zoom,
    )
}

#[test]
fn sibling_gap_normalizes_dense_orders_and_keeps_multi_selection_order() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 40.0, 80.0));
    let other_parent = graph.add_node(card(2, 40.0, 300.0));
    let upper = graph.add_node(card(3, 310.0, 100.0).with_branch_parent(parent, 0));
    let lower = graph.add_node(card(4, 310.0, 176.0).with_branch_parent(parent, 1));
    let same_parent = graph.add_node(card(5, 610.0, 280.0).with_branch_parent(parent, 2));
    let later = graph.add_node(card(6, 610.0, 400.0).with_branch_parent(other_parent, 20));
    let earlier = graph.add_node(card(7, 610.0, 340.0).with_branch_parent(other_parent, 10));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::mindmap();
    profile.drop.single_node_reparent_only = false;
    let mut engine = CanvasEngine::new(profile);

    let gap = ViewPoint::new(350.0, 160.0);
    start_drag(&mut engine, &mut store, ViewPoint::new(650.0, 300.0));
    drag_move(&mut engine, &mut store, gap);
    let preview = engine.presentation(&store).drop_preview.unwrap();
    assert!(
        matches!(
            preview.intent,
            DropIntent::InsertSibling {
                parent: Some(p), before_node: Some(a), after_node: Some(b),
                indicator_start, indicator_end, ..
            } if p == parent && a == upper && b == lower
                && indicator_start == CanvasPoint::new(310.0, 158.0)
                && indicator_end == CanvasPoint::new(390.0, 158.0)
        ),
        "{preview:?}"
    );
    let effects = release(&mut engine, &mut store, gap);
    let receipt = applied(effects.last_apply_outcome().cloned().unwrap());
    assert!(receipt.delta.hierarchy_changed);
    assert_eq!(
        [upper, same_parent, lower].map(|id| store.node(id).unwrap().sibling_order),
        [0, 10, 20]
    );
    assert_eq!(
        engine.view().branch_children(Some(parent)),
        &[upper, same_parent, lower]
    );

    store
        .move_nodes([
            (same_parent, CanvasPoint::new(310.0, 176.0)),
            (lower, CanvasPoint::new(310.0, 248.0)),
        ])
        .unwrap();
    select_nodes(&mut engine, &store, [earlier, later]);
    start_drag(&mut engine, &mut store, ViewPoint::new(650.0, 420.0));
    drag_move(&mut engine, &mut store, gap);
    let effects = release(&mut engine, &mut store, ViewPoint::new(350.0, 230.0));
    let receipt = applied(effects.last_apply_outcome().cloned().unwrap());
    assert_eq!(
        [upper, same_parent, lower].map(|id| store.node(id).unwrap().sibling_order),
        [0, 10, 20]
    );
    assert!(receipt.delta.hierarchy_changed);
    let siblings = engine.view().branch_children(Some(parent));
    let block = siblings.iter().position(|&id| id == earlier).unwrap();
    assert_eq!(
        &siblings[block - 1..block + 2],
        &[same_parent, earlier, later]
    );
    assert!(block > 0 && block + 2 < siblings.len());
    assert_eq!(siblings.first(), Some(&upper));
    assert_eq!(siblings.last(), Some(&lower));
    assert!(siblings.windows(2).all(|pair| {
        store.graph().nodes[&pair[0]].sibling_order < store.graph().nodes[&pair[1]].sibling_order
    }));
    assert!(engine.view().branch_children(Some(other_parent)).is_empty());
}

#[test]
fn gap_requires_document_adjacency_after_excluding_dragged_siblings() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 40.0, 80.0));
    let top = graph.add_node(card(2, 310.0, 100.0).with_branch_parent(parent, -10));
    let middle = graph.add_node(
        card(3, 610.0, 300.0)
            .with_branch_parent(parent, 0)
            .with_branch_side(BranchSide::Right),
    );
    let bottom = graph.add_node(card(4, 310.0, 176.0).with_branch_parent(parent, 10));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.sync(&store);
    let point = CanvasPoint::new(350.0, 160.0);
    assert_eq!(
        probe_drop(&store, engine.view(), point, &[], engine.profile().drop),
        DropPreview::canvas(point),
    );

    let gap = ViewPoint::new(point.x, point.y);
    start_drag(&mut engine, &mut store, ViewPoint::new(650.0, 320.0));
    drag_move(&mut engine, &mut store, gap);
    assert!(matches!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::InsertSibling { before_node: Some(before), after_node: Some(after), .. }
            if before == top && after == bottom
    ));
    let previous_topology = store.revisions().topology;
    let receipt = applied(
        release(&mut engine, &mut store, gap)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert_eq!(receipt.delta.dirty_nodes, [middle]);
    assert!(!receipt.delta.hierarchy_changed);
    assert_eq!(store.revisions().topology, previous_topology);
    assert_eq!(
        engine.view().branch_children(Some(parent)),
        &[top, middle, bottom]
    );
}

#[test]
fn adjacent_column_does_not_block_another_columns_gap() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 40.0, 80.0));
    let top = graph.add_node(card(2, 310.0, 100.0).with_branch_parent(parent, 0));
    let bottom = graph.add_node(card(3, 310.0, 176.0).with_branch_parent(parent, 10));
    let beside = graph.add_node(card(4, 394.0, 140.0).with_branch_parent(parent, 20));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let point = CanvasPoint::new(349.0, 160.0);
    let probe = |source: &Graph, view: &CanvasView| {
        probe_drop(source, view, point, &[], DropPolicy::default())
    };
    assert!(matches!(
        probe(&graph, &view).intent,
        DropIntent::InsertSibling { before_node: Some(before), after_node: Some(after), .. }
            if before == top && after == bottom
    ));
    graph.nodes.get_mut(&beside).unwrap().pos.x = 355.0;
    view.sync_graph(&graph);
    assert_eq!(probe(&graph, &view), DropPreview::canvas(point));
}

#[test]
fn foreground_with_no_enabled_intent_falls_back_to_the_frame() {
    let mut graph: Graph = Graph::new();
    let frame_rect = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(200.0, 200.0),
    );
    let frame = graph.add_node(Node::container_frame("frame", frame_rect, ()));
    let foreground = graph.add_node(card(1, 150.0, 150.0).with_container(frame));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let point = CanvasPoint::new(190.0, 170.0);
    let mut config = DropPolicy::default();
    config.merge_mode = DropMergeMode::Disabled;
    config.child_zone = ChildDropZoneMode::Disabled;
    let probe = |config| probe_drop(&graph, &view, point, &[], config);
    assert_eq!(
        probe(config),
        DropPreview::new(
            DropIntent::InsideContainer { container: frame },
            Some(frame),
            Some(frame_rect),
        )
    );
    config.enable_container_drop = false;
    assert_eq!(probe(config), DropPreview::canvas(point));
    config.enable_container_drop = true;
    config.merge_mode = DropMergeMode::CenterZone;
    assert_eq!(
        probe(config).intent,
        DropIntent::MergeInto { target: foreground }
    );
}

#[test]
fn branch_and_container_targets_are_excluded_on_their_own_axes() {
    for branch_descendant in [true, false] {
        let mut graph: Graph = Graph::new();
        let dragged = graph.add_node(card(1, 130.0, 140.0).with_is_container(true));
        let bounds = CanvasRect::new(
            CanvasPoint::new(400.0, 100.0),
            CanvasSize::new(200.0, 160.0),
        );
        let frame = Node::container_frame("frame", bounds, ());
        let frame = graph.add_node(if branch_descendant {
            frame.with_branch_parent(dragged, 0)
        } else {
            frame.with_container(dragged)
        });
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::spatial_hypertext();
        profile.gestures.carry_container_members = false;
        let mut engine = CanvasEngine::new(profile);
        let destination = ViewPoint::new(470.0, 160.0);
        start_drag(&mut engine, &mut store, ViewPoint::new(170.0, 160.0));
        drag_move(&mut engine, &mut store, destination);
        let expected = if branch_descendant {
            DropIntent::InsideContainer { container: frame }
        } else {
            DropIntent::Canvas {
                pos: CanvasPoint::new(470.0, 160.0),
            }
        };
        assert_eq!(
            engine.presentation(&store).drop_preview.unwrap().intent,
            expected
        );
        let receipt = applied(
            release(&mut engine, &mut store, destination)
                .last_apply_outcome()
                .cloned()
                .unwrap(),
        );
        assert_eq!(receipt.delta.dirty_nodes, [dragged]);
        assert_eq!(receipt.delta.hierarchy_changed, branch_descendant);
        assert_eq!(
            store.node(dragged).unwrap().container,
            branch_descendant.then_some(frame)
        );
        assert!(store.graph().validate().is_ok());
    }
}

#[test]
fn branch_drop_moves_selected_descendants_without_reparenting_them() {
    for insert_sibling in [false, true] {
        let mut graph: Graph = Graph::new();
        let target = graph.add_node(card(1, 300.0, 100.0));
        let above = graph.add_node(card(2, 420.0, 100.0).with_branch_parent(target, 0));
        let below = graph.add_node(card(3, 420.0, 176.0).with_branch_parent(target, 100));
        let root = graph.add_node(card(4, 120.0, 280.0));
        let intermediate = graph.add_node(card(5, 220.0, 280.0).with_branch_parent(root, 0));
        let leaf = graph.add_node(card(6, 320.0, 280.0).with_branch_parent(intermediate, 0));
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::mindmap();
        profile.drop.single_node_reparent_only = false;
        let mut engine = CanvasEngine::new(profile);
        select_nodes(&mut engine, &store, [root, leaf]);
        start_drag(&mut engine, &mut store, ViewPoint::new(160.0, 300.0));
        let destination = if insert_sibling {
            ViewPoint::new(460.0, 158.0)
        } else {
            ViewPoint::new(371.0, 120.0)
        };
        drag_move(&mut engine, &mut store, destination);
        let effects = engine.dispatch_with_drop_handler(
            &mut store, CanvasInput::PointerUp(pointer(destination)), input_context(),
            |_, _, request| {
                let batch = request.default_batch;
                assert!(matches!(batch.changes.as_slice(), [
                    GraphChange::MoveNodes(moves),
                    GraphChange::ReparentBranch { node, parent: Some(parent), sibling_order, side },
                ] if moves.len() == 3 && *node == root && *parent == target
                    && (*sibling_order, *side) == if insert_sibling { (50, Some(BranchSide::Right)) } else { (110, Some(BranchSide::Right)) }
                ));
                DropCommitOutcome::Unhandled
            },
        );
        assert!(effects.events.iter().any(|event| matches!(event, CanvasEvent::DropCommitted { drag_roots, dragging_nodes, .. } if drag_roots == &[root] && dragging_nodes == &[root, intermediate, leaf])));
        let receipt = applied(effects.last_apply_outcome().cloned().unwrap());
        assert_eq!(receipt.delta.dirty_nodes, [root, intermediate, leaf]);
        assert!(receipt.delta.hierarchy_changed);
        let expected: &[_] = if insert_sibling {
            &[above, root, below]
        } else {
            &[above, below, root]
        };
        assert_eq!(engine.view().branch_children(Some(target)), expected);
        assert_eq!(store.node(intermediate).unwrap().branch_parent, Some(root));
        assert_eq!(store.node(leaf).unwrap().branch_parent, Some(intermediate));
        assert_ne!(
            store.node(leaf).unwrap().pos,
            CanvasPoint::new(320.0, 280.0)
        );
    }
}

#[test]
fn sibling_insert_uses_remaining_keys_before_normalizing_at_i64_limits() {
    for (append, exhausted) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut graph: Graph = Graph::new();
        let parent = graph.add_node(card(1, 90.0, 100.0));
        let last_key = if append { i64::MAX } else { i64::MIN };
        let neighbor_key = match (append, exhausted) {
            (_, true) => last_key,
            (true, false) => last_key - 1,
            (false, false) => last_key + 1,
        };
        let neighbor =
            graph.add_node(card(2, 310.0, 100.0).with_branch_parent(parent, neighbor_key));
        let dragged = graph.add_node(card(3, 610.0, 280.0));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
        start_drag(&mut engine, &mut store, ViewPoint::new(650.0, 300.0));
        let destination = ViewPoint::new(350.0, if append { 138.0 } else { 102.0 });
        drag_move(&mut engine, &mut store, destination);
        let expected = if append {
            [neighbor, dragged]
        } else {
            [dragged, neighbor]
        };
        let effects = engine.dispatch_with_drop_handler(
            &mut store, CanvasInput::PointerUp(pointer(destination)), input_context(),
            |_, _, request| {
                let batch = request.default_batch;
                assert_eq!(batch.changes.iter().any(|change| matches!(change,
                    GraphChange::ReorderSiblings { parent: Some(id), ordered_nodes } if *id == parent && ordered_nodes == &expected
                )), exhausted);
                DropCommitOutcome::Unhandled
            },
        );
        let receipt = applied(effects.last_apply_outcome().cloned().unwrap());
        assert_eq!(receipt.delta.dirty_nodes.contains(&neighbor), exhausted);
        assert_eq!(engine.view().branch_children(Some(parent)), &expected);
        if exhausted {
            assert_eq!(store.node(expected[0]).unwrap().sibling_order, 0);
            assert_eq!(store.node(expected[1]).unwrap().sibling_order, 10);
        } else {
            assert_eq!(store.node(neighbor).unwrap().sibling_order, neighbor_key);
            assert_eq!(store.node(dragged).unwrap().sibling_order, last_key);
        }
    }
}

#[test]
fn free_canvas_detach_respects_frame_boundary_extent_and_config() {
    let bounds = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(200.0, 160.0),
    );
    for (extent, enabled, release_x, detached) in [
        (NodeExtent::Unbounded, true, 340.0, true),
        (NodeExtent::Unbounded, true, 300.0, false),
        (NodeExtent::Unbounded, false, 340.0, false),
        (NodeExtent::Container, true, 340.0, false),
        (NodeExtent::Rect(bounds), true, 410.0, false),
    ] {
        let mut graph: Graph = Graph::new();
        let frame = graph.add_node(Node::container_frame("frame", bounds, ()));
        let member = graph.add_node(
            card(1, 130.0, 140.0)
                .with_container(frame)
                .with_extent(extent)
                .with_expand_container(detached),
        );
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::spatial_hypertext();
        profile.drop.enable_container_drop = enabled;
        let mut engine = CanvasEngine::new(profile);
        start_drag(&mut engine, &mut store, ViewPoint::new(170.0, 160.0));
        let pos = ViewPoint::new(release_x, 160.0);
        drag_move(&mut engine, &mut store, pos);
        let receipt = applied(
            release(&mut engine, &mut store, pos)
                .last_apply_outcome()
                .cloned()
                .unwrap(),
        );
        assert_eq!(receipt.delta.hierarchy_changed, detached);
        assert_eq!(
            store.node(member).unwrap().container,
            (!detached).then_some(frame)
        );
        assert_eq!(engine.view().node_rect(&store, frame), Some(bounds));
        if extent == NodeExtent::Rect(bounds) {
            assert_eq!(
                engine.view().node_rect(&store, member).unwrap().right(),
                bounds.right()
            );
        }
    }
}

#[test]
fn selected_cards_detach_independently_using_their_final_centers() {
    let mut graph: Graph = Graph::new();
    let bounds = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(300.0, 200.0),
    );
    let frame = graph.add_node(Node::container_frame("frame", bounds, ()));
    let stays = graph.add_node(card(1, 130.0, 140.0).with_container(frame));
    let leaves = graph.add_node(card(2, 300.0, 140.0).with_container(frame));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    select_nodes(&mut engine, &store, [stays, leaves]);
    start_drag(&mut engine, &mut store, ViewPoint::new(340.0, 160.0));
    let destination = ViewPoint::new(440.0, 160.0);
    drag_move(&mut engine, &mut store, destination);
    let receipt = applied(
        release(&mut engine, &mut store, destination)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert_eq!(receipt.delta.dirty_nodes, [stays, leaves]);
    assert!(receipt.delta.hierarchy_changed);
    assert_eq!(store.node(stays).unwrap().container, Some(frame));
    assert_eq!(store.node(leaves).unwrap().container, None);
}

#[test]
fn reassignment_expands_only_the_new_container() {
    let mut graph: Graph = Graph::new();
    let first_bounds = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(200.0, 160.0),
    );
    let second_bounds = CanvasRect::new(CanvasPoint::new(500.0, 100.0), first_bounds.size);
    let first = graph.add_node(Node::container_frame("first", first_bounds, ()));
    let second = graph.add_node(Node::container_frame("second", second_bounds, ()));
    let member = graph.add_node(
        card(1, 130.0, 140.0)
            .with_container(first)
            .with_expand_container(true),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::spatial_hypertext();
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    start_drag(&mut engine, &mut store, ViewPoint::new(170.0, 160.0));
    let destination = ViewPoint::new(690.0, 160.0);
    drag_move(&mut engine, &mut store, destination);
    let receipt = applied(
        release(&mut engine, &mut store, destination)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert_eq!(receipt.delta.dirty_nodes.len(), 2);
    assert!(receipt.delta.dirty_nodes.contains(&member));
    assert!(receipt.delta.dirty_nodes.contains(&second));
    assert!(receipt.delta.hierarchy_changed);
    assert_eq!(store.node(member).unwrap().container, Some(second));
    assert_eq!(engine.view().node_rect(&store, first), Some(first_bounds));
    assert_eq!(
        engine.view().node_rect(&store, second).unwrap().right(),
        746.0
    );
}

#[test]
fn gap_probe_handles_small_cards_zoom_limits_and_excluded_targets() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 40.0, 90.0));
    let upper = graph.add_node(
        card(2, 300.0, 100.0)
            .with_branch_parent(parent, i64::MIN)
            .with_fixed_size(CanvasSize::new(0.5, 0.5)),
    );
    let lower = graph.add_node(card(3, 304.0, 120.0).with_branch_parent(parent, i64::MAX));
    let mut profile = CanvasProfile::mindmap();
    profile.camera.zoom_range = ZoomRange::new(0.001, 1024.0);
    profile.drop.merge_mode = DropMergeMode::CenterZone;
    let mut engine = CanvasEngine::new(profile);
    let empty: Graph = Graph::new();
    let mut config = profile.drop;
    let gap = CanvasPoint::new(302.0, 110.0);
    assert_eq!(
        probe_drop(&empty, engine.view(), gap, &[], config).intent,
        DropIntent::Canvas { pos: gap }
    );
    let mut target = RecordingTarget::new(GraphStore::new(graph)).without_revisions();
    engine.sync(&target);
    let center = CanvasPoint::new(300.25, 100.25);
    assert_eq!(
        probe_drop(&target, engine.view(), center, &[], config).intent,
        DropIntent::MergeInto { target: upper }
    );
    for (zoom, within_probe) in [(0.001, true), (1.0, true), (1024.0, false)] {
        assert!(engine.center_on(VIEWPORT, gap, zoom, None));
        assert_eq!(engine.viewport().zoom, zoom);
        let screen = engine.viewport().screen_point_for_canvas(gap).unwrap();
        let entered = engine.dispatch(
            &mut target,
            CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                payload_id: "excerpt".into(),
                sample: pointer(screen),
            }),
            input_context(),
        );
        assert!(entered.redraw);
        let preview = engine.presentation(&target).drop_preview.unwrap();
        if within_probe {
            assert!(matches!(preview.intent, DropIntent::InsertSibling {
                before_node: Some(a), after_node: Some(b), indicator_start, indicator_end, ..
            } if a == upper && b == lower && indicator_start.y == 110.25 && indicator_end.y == 110.25));
        } else {
            assert!(matches!(preview.intent, DropIntent::Canvas { .. }));
        }
        engine.dispatch(
            &mut target,
            CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
            input_context(),
        );
        assert!(engine.presentation(&target).drop_preview.is_none());
    }
    assert!(target.last_batch.is_none());
    engine.set_viewport(ViewportTransform::default());
    assert_eq!(
        probe_drop(&target, engine.view(), gap, &[parent], config).intent,
        DropIntent::Canvas { pos: gap }
    );
    config.gap_probe_margin_px = 1.0;
    assert_eq!(
        probe_drop(&target, engine.view(), gap, &[], config).intent,
        DropIntent::Canvas { pos: gap }
    );
}
