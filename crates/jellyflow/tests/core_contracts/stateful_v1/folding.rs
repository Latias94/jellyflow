use jellyflow::GraphSource as _;
use jellyflow::{
    BranchSide, CanvasEngine, CanvasPoint, CanvasProfile, CanvasSize, CanvasView, DropIntent, Edge,
    EdgeKind, Graph, GraphChange, GraphStore, LayoutAnimator, LayoutSnapshot, LogicalKey,
    ModifiersState, Node, NodeId, NodeMeasurement, NodeSizing, PointerCaptureEffect,
    PortMeasurement, ViewPoint,
};

use super::support::{
    ObservedSource, RecordingTarget, VIEWPORT, applied, card, drag_move, frame, key, release,
    start_drag, tick,
};

#[test]
fn spawn_motion_starts_at_the_anchor_and_settles_without_idle_ticks() {
    let mut graph = Graph::<(), (), ()>::new();
    let target = CanvasPoint::new(250.0, 100.0);
    let anchor = CanvasPoint::new(50.0, 100.0);
    let root = graph.add_node(card(1, anchor.x, anchor.y).with_collapsed(true));
    let node = graph.add_node(card(2, target.x, target.y).with_branch_parent(root, 0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let prior_position = CanvasPoint::new(100.0, 100.0);
    let mut before = LayoutSnapshot::default();
    before.positions.insert(node, prior_position);
    assert!(engine.animate_layout_from_rect_snapshot(&before, &store));
    assert_eq!(
        engine.presentation(&store).node_visual_overrides[&node],
        prior_position
    );

    assert!(engine.toggle_view_collapsed(&store, root));
    assert_eq!(
        engine.presentation(&store).node_visual_overrides[&node],
        anchor
    );
    assert!(engine.needs_tick());
    assert!(tick(&mut engine, &mut store, 0.10).needs_tick);
    let halfway = engine.presentation(&store).node_visual_overrides[&node];
    assert!(anchor.x < halfway.x && halfway.x < target.x);
    assert_eq!(store.node(node).unwrap().pos, target);
    for _ in 0..19 {
        tick(&mut engine, &mut store, 0.05);
    }
    assert!(!tick(&mut engine, &mut store, 0.05).needs_tick);
    assert!(engine.presentation(&store).node_visual_overrides.is_empty());
    assert_eq!(engine.capture_layout_snapshot(&store)[&node], target);
    assert!(!tick(&mut engine, &mut store, 0.10).redraw);

    engine.set_reduce_motion(true);
    assert!(engine.toggle_view_collapsed(&store, root));
    assert!(engine.toggle_view_collapsed(&store, root));
    assert!(engine.view().is_node_effectively_visible(node));
    assert!(!engine.needs_tick());

    let mut immediate = LayoutAnimator::new(0.0);
    assert!(!immediate.animate_spawn_from(anchor, [(node, target)]));
    assert!(!immediate.is_active());
}

#[test]
fn cyclic_outline_roots_are_deterministic_and_share_canvas_folding() {
    let mut graph: Graph = Graph::new();
    let first = NodeId::from_u64(2);
    let second = NodeId::from_u64(3);
    let third = NodeId::from_u64(4);
    let fourth = NodeId::from_u64(5);
    let lower_id_descendant = graph.add_node(card(1, 100.0, 200.0).with_branch_parent(second, 1));
    graph.add_node(card(2, 100.0, 100.0).with_branch_parent(second, 0));
    graph.add_node(card(3, 200.0, 100.0).with_branch_parent(first, 0));
    graph.add_node(card(4, 350.0, 100.0).with_branch_parent(fourth, 0));
    graph.add_node(card(5, 450.0, 100.0).with_branch_parent(third, 0));
    let source = ObservedSource::new(&graph);
    let mut view = CanvasView::new();
    view.sync_graph(&source);
    let rows = |view: &CanvasView| {
        view.build_outline_projection()
            .into_iter()
            .map(|row| (row.node, row.depth, row.parent))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(&view),
        [
            (first, 0, None),
            (second, 1, Some(first)),
            (lower_id_descendant, 2, Some(second)),
            (third, 0, None),
            (fourth, 1, Some(third)),
        ]
    );
    assert!(view.set_view_collapsed(&source, first, Some(true)));
    assert_eq!(
        rows(&view),
        [(first, 0, None), (third, 0, None), (fourth, 1, Some(third))]
    );
    assert!(!view.is_node_effectively_visible(second));
    assert_eq!(
        view.visible_endpoint_or_proxy(lower_id_descendant),
        Some(first)
    );
    assert_eq!(view.collapsed_descendant_count(first), 2);
    assert!(view.set_focus_root(&source, Some(third)));
    assert_eq!(rows(&view), [(third, 0, None), (fourth, 1, Some(third))]);
    assert!(!view.is_node_effectively_visible(first));
    assert!(view.set_focus_root(&source, None));
    assert_eq!(rows(&view)[0], (first, 0, None));
}

#[test]
fn cyclic_external_branch_and_container_hierarchies_terminate() {
    let mut graph: Graph = Graph::new();
    let a = NodeId::from_u64(1);
    let b = NodeId::from_u64(2);
    let c = NodeId::from_u64(3);
    graph.add_node(
        card(1, 100.0, 100.0)
            .with_branch_parent(c, 0)
            .with_container(b)
            .with_is_container(true),
    );
    graph.add_node(
        card(2, 250.0, 100.0)
            .with_branch_parent(a, 0)
            .with_container(a)
            .with_is_container(true),
    );
    graph.add_node(card(3, 400.0, 100.0).with_branch_parent(b, 0));
    let root = graph.add_node(card(4, 50.0, 280.0));
    assert!(graph.validate().is_err());
    let mut target = RecordingTarget::new(GraphStore::new(graph)).without_revisions();
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.sync(&target);
    assert_eq!(engine.view().ancestors(a), [c, b]);
    assert_eq!(engine.view().descendants(a), [b, c]);
    assert_eq!(engine.view().container_children(a), [b]);
    assert_eq!(engine.view().container_children(b), [a]);
    assert_eq!(engine.view().build_outline_projection()[0].node, root);
    assert!(engine.set_focus_root(&target, Some(a)));
    let outline = engine.view().build_outline_projection();
    let rows: Vec<_> = outline
        .iter()
        .map(|row| (row.node, row.depth, row.parent))
        .collect();
    assert_eq!(rows, [(a, 0, None), (b, 1, Some(a)), (c, 2, Some(b))]);

    let start = ViewPoint::new(140.0, 120.0);
    let end = ViewPoint::new(290.0, 120.0);
    start_drag(&mut engine, &mut target, start);
    drag_move(&mut engine, &mut target, end);
    let presentation = engine.presentation(&target);
    assert_eq!(
        presentation
            .dragging_nodes
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [a, b, c]
    );
    assert!(matches!(
        presentation.drop_preview.unwrap().intent,
        DropIntent::Canvas { .. }
    ));
    let effects = release(&mut engine, &mut target, end);
    let receipt = applied(effects.last_apply_outcome().cloned().unwrap());
    assert_eq!(receipt.delta.dirty_nodes, [a, b, c]);
    assert!(!receipt.delta.hierarchy_changed);
    let batch = target.last_batch.as_ref().unwrap();
    assert!(
        matches!(batch.changes.as_slice(), [GraphChange::MoveNodes(moves)] if moves.len() == 3)
    );
    assert_eq!(batch.source_id, Some(target.source_id()));
    assert_eq!(batch.expected_topology_rev, None);
    assert_eq!(batch.expected_geometry_rev, None);
    assert_eq!(effects.capture, PointerCaptureEffect::Release);
    assert!(!engine.needs_tick());
}

#[test]
fn container_size_animation_protects_canonical_measurements_and_settles_without_idle_ticks() {
    let mut graph = Graph::<(), (), ()>::new();
    let mut container = Node::new("frame", CanvasPoint::new(40.0, 40.0), ())
        .with_fixed_size(CanvasSize::new(300.0, 200.0))
        .with_z_index(-1);
    container.is_container = true;
    let fid = graph.add_node(container);
    let mut store = GraphStore::new(graph);

    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    let before = engine.capture_layout_rect_snapshot(&store);
    let receipt = applied(engine.command(
        &mut store,
        vec![
            GraphChange::MoveNodes(vec![(fid, CanvasPoint::new(80.0, 60.0))]),
            GraphChange::ResizeNode {
                node: fid,
                sizing: NodeSizing::fixed(500.0, 320.0),
            },
        ],
    ));
    assert_eq!(receipt.delta.dirty_nodes, [fid]);
    assert!(engine.animate_layout_from_rect_snapshot(&before, &store));
    assert!(engine.needs_tick());

    assert!(tick(&mut engine, &mut store, 0.10).needs_tick);
    let mount = engine.begin_frame(&store, VIEWPORT);
    let anim_size = mount
        .presentation
        .node_size_overrides
        .get(&fid)
        .copied()
        .expect("frame size override active mid-animation");
    assert!(anim_size.width > 300.0 && anim_size.width < 500.0);
    assert!(anim_size.height > 200.0 && anim_size.height < 320.0);
    let item = mount
        .backdrop_nodes
        .iter()
        .find(|n| n.id == fid)
        .expect("frame in backdrop_nodes");
    assert!(item.animating_size);
    assert!(
        !item.accepts_canonical_measurement(),
        "animating container must not overwrite canonical measurements"
    );
    let plan = engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            fid,
            anim_size,
            PortMeasurement::Unreported,
        )],
    );
    assert_eq!(plan.backdrop_nodes[0].known_size, anim_size);
    assert_eq!(engine.view().node_size(fid), None);

    for _ in 0..19 {
        tick(&mut engine, &mut store, 0.05);
    }
    assert!(!tick(&mut engine, &mut store, 0.05).needs_tick);
    assert!(!engine.needs_tick());
    assert!(!tick(&mut engine, &mut store, 0.10).redraw);
    let settled_plan = frame(&mut engine, &store, VIEWPORT);
    let settled_item = settled_plan
        .backdrop_nodes
        .iter()
        .find(|n| n.id == fid)
        .unwrap();
    assert!(!settled_item.animating_size);
    assert!(settled_item.accepts_canonical_measurement());
    assert_eq!(settled_item.known_size, CanvasSize::new(500.0, 320.0));
}

#[test]
fn keyboard_toggle_collapse_triggers_spawn_animation_and_engine_commands_work() {
    let mut graph = Graph::<(), (), ()>::new();
    let root = graph.add_node(card(1, 80.0, 100.0));
    let mut child_node = card(2, 340.0, 100.0);
    child_node.branch_parent = Some(root);
    child_node.branch_side = BranchSide::Right;
    let child = graph.add_node(child_node);
    let edge = graph.add_edge(Edge::between_nodes(root, child).with_kind(EdgeKind::Structural));
    let mut store = GraphStore::new(graph);

    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    engine.select_node(&store, Some(root));

    key(
        &mut engine,
        &mut store,
        LogicalKey::Char('f'),
        ModifiersState::default(),
    );
    assert!(!engine.view().is_node_effectively_visible(child));

    let effects = key(
        &mut engine,
        &mut store,
        LogicalKey::Char('f'),
        ModifiersState::default(),
    );
    assert!(engine.view().is_node_effectively_visible(child));
    assert!(effects.redraw);
    assert!(
        engine.needs_tick(),
        "keyboard F unfold must animate revealed descendants"
    );
    assert_eq!(
        engine.presentation(&store).node_visual_overrides[&child],
        CanvasPoint::new(80.0, 100.0)
    );

    assert_eq!(
        applied(engine.set_nodes_muted(&mut store, vec![child], true))
            .delta
            .dirty_nodes,
        [child]
    );
    assert!(store.graph().nodes[&child].muted);
    assert_eq!(
        applied(engine.set_nodes_locked(&mut store, vec![child], true))
            .delta
            .dirty_nodes,
        [child]
    );
    assert!(store.graph().nodes[&child].locked);
    assert_eq!(store.graph().nodes[&child].draggable, None);
    let receipt = applied(engine.dissolve_node(&mut store, child));
    assert_eq!(receipt.delta.removed_nodes, [child]);
    assert_eq!(receipt.delta.removed_edges, [edge]);
    assert!(!store.graph().nodes.contains_key(&child));
    assert!(store.undo());
    assert!(store.graph().nodes.contains_key(&child));
}
