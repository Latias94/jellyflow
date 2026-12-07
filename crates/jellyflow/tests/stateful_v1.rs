//! Integration coverage for v1 geometry, semantic gestures, and controlled graph sources.

use std::cell::Cell;

use jellyflow::{
    AxisSize, BranchSide, CanvasEngine, CanvasEvent, CanvasKeyAction, CanvasPoint, CanvasRect,
    CanvasSize, CanvasView, ChangeBatch, DropIntent, DropPreview, DropZoneConfig, Edge, EdgeAnchor,
    EdgeEndpoint, EdgeEndpointPosition, EdgeFacts, EdgeHitTestOptions, EdgeId, EdgeKind,
    EdgePathAnchor, EdgePathRef, EdgePosition, EdgeRoute, FloatingStrategy, Graph, GraphChange,
    GraphDelta, GraphId, GraphPolicy, GraphRevisions, GraphSource, GraphStore, HandlePosition,
    InteractionConfig, InteractionPresentation, MeasuredPort, MeasurementKind, MiniMapOptions,
    MiniMapProjection, ModifiersState, Node, NodeExtent, NodeFacts, NodeId, NodeLod, NodeSizing,
    PathCommand, PointerButton, PointerCaptureEffect, Port, PortCapacity, PortDirection, PortId,
    RenderLayoutOptions, ResizeHandle, SelectionMode, SessionEffects, ToolMode, ViewPoint,
    ViewRect, ViewSize, ViewState, ViewportHistory, ViewportTransform, ViewportTransition,
    build_minimap_scene, edge_path_distance, evaluate_drop_zone, resolve_edge_path,
    resolve_edge_path_ex,
};
use serde::{Serialize, de::DeserializeOwned};

const VIEWPORT: ViewSize = ViewSize::new(1000.0, 800.0);

fn card(id: u64, x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(80.0, 40.0))
}

fn start_drag<N>(engine: &mut CanvasEngine, store: &GraphStore<N>, node: NodeId, pos: ViewPoint) {
    let capture = engine.session.on_node_drag_down(
        store,
        &mut engine.view,
        node,
        pos,
        ModifiersState::default(),
        &store.policy(),
    );
    assert_eq!(
        capture.capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
}

fn release<N>(engine: &mut CanvasEngine, store: &GraphStore<N>, pos: ViewPoint) -> SessionEffects {
    engine.session.on_pointer_up(
        store,
        &mut engine.view,
        Some(PointerButton::Left),
        pos,
        &store.policy(),
        None,
    )
}

#[test]
fn mute_and_lock_are_atomic_undo_steps_and_reach_the_scene() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(1, 100.0, 100.0));
    let mut custom = card(2, 300.0, 100.0).with_resizable(true);
    custom.draggable = Some(true);
    let b = graph.add_node(custom);
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store: GraphStore = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let policy = store.policy();
    let options = RenderLayoutOptions::default().with_viewport_size(VIEWPORT);
    engine.sync(&store);

    let missing = NodeId::from_u64(3);
    let original_revisions = store.revisions();
    assert!(store.set_nodes_muted([a, missing], true).is_err());
    assert!(store.set_nodes_locked([b, missing], true).is_err());
    assert!(!store.node(a).unwrap().muted);
    assert_eq!(store.node(b).unwrap().resizable, Some(true));
    assert!(!store.undo());
    assert_eq!(store.revisions(), original_revisions);

    assert!(store.set_nodes_muted([a, b, a], true).unwrap());
    let muted_revisions = store.revisions();
    assert_ne!(
        muted_revisions.spatial_key(),
        original_revisions.spatial_key()
    );
    assert!(!store.set_nodes_muted([a, b], true).unwrap());
    assert_eq!(store.revisions(), muted_revisions);
    assert!(store.set_nodes_locked([a, b], true).unwrap());
    assert!(!store.set_nodes_locked([a, b], true).unwrap());
    let (_, plan) = engine.plan_frame(&store, &policy, options);
    assert_eq!(plan.foreground_nodes.len(), 2);
    assert!(
        plan.foreground_nodes
            .iter()
            .all(|item| { item.muted && item.locked && !item.resizable })
    );
    assert_eq!(plan.visible_edges, [edge]);

    assert!(store.undo());
    assert_eq!(store.node(a).unwrap().draggable, None);
    assert_eq!(store.node(a).unwrap().resizable, None);
    assert_eq!(store.node(b).unwrap().draggable, Some(true));
    assert_eq!(store.node(b).unwrap().resizable, Some(true));
    let (_, unlocked) = engine.plan_frame(&store, &policy, options);
    assert!(
        unlocked
            .foreground_nodes
            .iter()
            .all(|item| item.muted && !item.locked)
    );
    assert!(store.undo());
    assert!(!store.node(a).unwrap().muted && !store.node(b).unwrap().muted);
    assert!(!store.undo());
    assert!(store.redo() && store.redo());
    let (_, restored) = engine.plan_frame(&store, &policy, options);
    assert!(
        restored
            .foreground_nodes
            .iter()
            .all(|item| item.muted && item.locked)
    );

    let edits = json_roundtrip(&[
        GraphChange::SetNodesMuted {
            nodes: vec![a, b],
            muted: false,
        },
        GraphChange::SetNodesLocked {
            nodes: vec![a, b],
            locked: false,
        },
    ]);
    assert!(store.apply_changes(&edits).unwrap().changed);
    assert!(!store.node(a).unwrap().muted);
    assert_eq!(store.node(a).unwrap().draggable, Some(true));
    assert_eq!(store.node(a).unwrap().resizable, Some(true));
    assert!(store.undo());
    assert!(store.node(a).unwrap().muted && store.node(b).unwrap().muted);
    assert_eq!(store.node(a).unwrap().draggable, Some(false));
    assert_eq!(store.node(b).unwrap().resizable, Some(false));
    assert!(
        store
            .apply_changes(&[
                GraphChange::SetNodesMuted {
                    nodes: vec![a, b],
                    muted: false
                },
                GraphChange::SetNodesLocked {
                    nodes: vec![missing],
                    locked: false
                },
            ])
            .is_err()
    );
    assert!(store.node(a).unwrap().muted && store.node(b).unwrap().muted);

    let mut clipboard = store.copy_subgraph([a, b]);
    let (pasted, edges) = store
        .paste_subgraph(&mut clipboard, CanvasPoint::new(0.0, 100.0))
        .unwrap();
    assert_eq!(edges.len(), 1);
    assert!(pasted.iter().all(|&id| store.node(id).unwrap().muted));

    let mut legacy = serde_json::to_value(card(4, 0.0, 0.0).with_muted(true)).unwrap();
    assert_eq!(
        legacy.as_object_mut().unwrap().remove("muted"),
        Some(true.into())
    );
    assert!(!serde_json::from_value::<Node>(legacy).unwrap().muted);
}

#[test]
fn screen_chrome_anchors_use_visible_geometry_and_hide_during_gestures() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(1, 100.0, 100.0));
    let b = graph.add_node(card(2, 380.0, 100.0));
    let offscreen = graph.add_node(card(3, 1040.0, 100.0));
    let child = graph.add_node(card(4, 100.0, 180.0).with_branch_parent(a, 0));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    let proxy_edge = graph.add_edge(Edge::between_nodes(child, b));
    let store: GraphStore = GraphStore::new(graph);
    let policy = store.policy();
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    engine.view.selection.nodes.extend([a, b, offscreen]);
    let midpoint = ViewPoint::new(280.0, 120.0);
    engine
        .session
        .on_pointer_move(&store, &mut engine.view, midpoint, VIEWPORT, &policy, None);
    let options = RenderLayoutOptions::default().with_viewport_size(VIEWPORT);
    let (_, idle) = engine.plan_frame(&store, &policy, options);
    assert_eq!(
        idle.selection_screen_bounds,
        Some(ViewRect::new(
            ViewPoint::new(100.0, 100.0),
            ViewSize::new(360.0, 40.0),
        ))
    );
    assert_eq!(idle.hovered_edge_midpoint, Some((edge, midpoint)));
    assert!(idle.edge_labels.is_empty());

    start_drag(&mut engine, &store, a, ViewPoint::new(140.0, 120.0));
    drag_move(&mut engine, &store, ViewPoint::new(200.0, 120.0));
    let mut presentation = engine.session.presentation(&store, &engine.view);
    assert!(presentation.dragging_nodes.contains(&a));
    presentation.hovered_edge = Some(edge);
    let drag = engine
        .view
        .build_render_layout_plan(&store, &presentation, &policy, options);
    assert_eq!(drag.selection_screen_bounds, None);
    assert_eq!(drag.hovered_edge_midpoint, None);

    engine.session.on_cancel();
    engine.session.on_pointer_leave();
    engine.session.set_tool_mode(ToolMode::Hand);
    let down = engine.session.on_canvas_pointer_down(
        &store,
        &mut engine.view,
        PointerButton::Left,
        midpoint,
        ModifiersState::default(),
        &policy,
    );
    assert!(down.needs_redraw && !down.needs_tick);
    let (_, pan) = engine.plan_frame(&store, &policy, options);
    assert_eq!(pan.selection_screen_bounds, None);
    assert_eq!(pan.hovered_edge_midpoint, None);

    let up = release(&mut engine, &store, midpoint);
    assert!(up.needs_redraw && !up.needs_tick);
    let (_, stationary) = engine.plan_frame(&store, &policy, options);
    assert_eq!(
        stationary.selection_screen_bounds,
        idle.selection_screen_bounds
    );
    assert!(engine.view.toggle_view_collapsed(&store, a));
    let mut presentation = InteractionPresentation::default();
    presentation.hovered_edge = Some(proxy_edge);
    let proxy = engine
        .view
        .build_render_layout_plan(&store, &presentation, &policy, options);
    assert!(proxy.visible_edges.contains(&proxy_edge));
    assert_eq!(proxy.hovered_edge_midpoint, None);
}

#[test]
fn viewport_history_deduplicates_valid_stops_and_bounds_backtracking() {
    let first = ViewportTransform::default();
    let second = ViewportTransform::new(CanvasPoint::new(60.0, 20.0), 1.5).unwrap();
    let third = ViewportTransform::new(CanvasPoint::new(100.0, -20.0), 2.0).unwrap();
    let mut history = ViewportHistory::default();
    assert!(!history.can_go_back() && !history.can_go_forward());
    history.push(first);
    history.push(ViewportTransform::new(CanvasPoint::new(0.000_001, 0.0), 1.0).unwrap());
    history.push(ViewportTransform {
        pan: CanvasPoint::default(),
        zoom: f32::NAN,
    });
    history.push(second);
    assert_eq!(history.go_back(third), Some(second));
    assert_eq!(history.go_back(second), Some(first));
    assert!(!history.can_go_back() && history.can_go_forward());
    assert_eq!(history.go_forward(first), Some(second));
    assert_eq!(history.go_forward(second), Some(third));
    assert!(!history.can_go_forward());
    assert_eq!(history.go_back(third), Some(second));
    history.push(second);
    assert!(!history.can_go_forward());
    history.clear();
    for x in 1..=40 {
        history.push(ViewportTransform::new(CanvasPoint::new(x as f32, 0.0), 1.0).unwrap());
    }
    let mut current = first;
    for x in (9..=40).rev() {
        current = history.go_back(current).unwrap();
        assert_eq!(current.pan.x, x as f32);
    }
    assert_eq!(history.go_back(current), None);
}

#[test]
fn camera_history_navigation_uses_the_destination_of_in_flight_motion() {
    let mut engine = CanvasEngine::default();
    let store = GraphStore::<(), (), ()>::new(Graph::new());
    let first = engine.view.viewport;
    let second = ViewportTransform::new(CanvasPoint::new(180.0, 120.0), 2.0).unwrap();
    let policy = store.policy();
    assert!(
        !engine
            .session
            .navigate_to(&mut engine.view, first, None)
            .needs_redraw
    );
    assert!(!engine.session.viewport_history().can_go_back());
    assert!(
        engine
            .session
            .navigate_to(&mut engine.view, second, Some(ViewportTransition::FAST))
            .needs_tick
    );
    assert_eq!(engine.view.viewport, first);
    let back = engine.session.on_key_action(
        &store,
        &mut engine.view,
        CanvasKeyAction::NavigateBack,
        &policy,
    );
    assert!(!back.needs_tick);
    assert_eq!(engine.view.viewport, first);
    assert!(engine.session.viewport_history().can_go_forward());
    let forward = engine.session.on_key_action(
        &store,
        &mut engine.view,
        CanvasKeyAction::NavigateForward,
        &policy,
    );
    assert!(forward.needs_tick);
    let settled = engine
        .session
        .on_tick(&store, &mut engine.view, 1.0, VIEWPORT, &policy, None);
    assert!(!settled.needs_tick);
    assert_eq!(engine.view.viewport, second);
}

#[test]
fn bookmarks_round_trip_with_the_view_and_default_in_older_states() {
    let mut graph = Graph::<(), (), ()>::new();
    let root = graph.add_node(card(1, 20.0, 30.0));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.save_bookmark("overview");
    assert!(view.set_focus_root(&graph, Some(root)));
    view.viewport = ViewportTransform::new(CanvasPoint::new(120.0, 70.0), 1.75).unwrap();
    view.save_bookmark("detail");
    view.save_bookmark("detail");
    assert_eq!(view.bookmarks().len(), 2);
    let bookmark = view.bookmark("detail").unwrap();
    assert_eq!(bookmark.focus_root, Some(root));
    assert_eq!(bookmark.viewport, view.viewport);
    assert_eq!(json_roundtrip(bookmark), *bookmark);

    let state = view.save_state();
    let mut restored = CanvasView::new();
    restored.restore_state(json_roundtrip(&state), &graph);
    assert_eq!(restored.save_state(), state);
    assert!(restored.remove_bookmark("detail"));
    assert!(!restored.remove_bookmark("detail"));
    let mut legacy = serde_json::to_value(state).unwrap();
    legacy.as_object_mut().unwrap().remove("bookmarks");
    assert!(
        serde_json::from_value::<ViewState>(legacy)
            .unwrap()
            .bookmarks
            .is_empty()
    );
}

#[test]
fn spawn_motion_starts_at_the_anchor_and_settles_without_idle_ticks() {
    let mut graph = Graph::<(), (), ()>::new();
    let target = CanvasPoint::new(250.0, 100.0);
    let node = graph.add_node(card(1, target.x, target.y));
    let anchor = CanvasPoint::new(50.0, 100.0);
    let mut engine = CanvasEngine::default();
    engine.sync(&graph);
    let animator = engine.session.layout_animator_mut();
    animator.duration_secs = 0.25;
    assert!(animator.animate_node(node, CanvasPoint::new(100.0, 100.0), target));
    assert!(animator.animate_spawn_from(anchor, [(node, target)]));
    assert_eq!(animator.visual_pos(node, target), anchor);
    assert!(engine.session.needs_tick());

    let advance = |engine: &mut CanvasEngine, dt| {
        engine.session.on_tick(
            &graph,
            &mut engine.view,
            dt,
            VIEWPORT,
            &GraphPolicy::default(),
            None,
        )
    };
    assert!(advance(&mut engine, 0.125).needs_tick);
    let halfway = engine.session.layout_animator().visual_pos(node, target);
    assert!(anchor.x < halfway.x && halfway.x < target.x);
    assert_eq!(graph.node(node).unwrap().pos, target);
    assert!(!advance(&mut engine, 0.125).needs_tick);
    assert_eq!(
        engine.session.layout_animator().visual_pos(node, target),
        target
    );
    assert!(!advance(&mut engine, 0.125).needs_redraw);
    for reduce_motion in [true, false] {
        let animator = engine.session.layout_animator_mut();
        animator.reduce_motion = reduce_motion;
        animator.duration_secs = if reduce_motion { 0.25 } else { 0.0 };
        assert!(!animator.animate_spawn_from(anchor, [(node, target)]));
        assert!(!engine.session.needs_tick());
    }
}

#[test]
fn edit_selection_requests_the_only_visible_selected_node() {
    let mut graph = Graph::<(), (), ()>::new();
    let a = graph.add_node(card(1, 20.0, 30.0));
    let b = graph.add_node(card(2, 220.0, 30.0));
    let mut child = card(3, 400.0, 30.0);
    child.hidden = true;
    let hidden = graph.add_node(child);
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let edit = |engine: &mut CanvasEngine| {
        engine.session.on_key_action(
            &store,
            &mut engine.view,
            CanvasKeyAction::EditSelection,
            &store.policy(),
        )
    };
    engine.view.selection.nodes.insert(hidden);
    assert!(edit(&mut engine).events.is_empty());
    engine.view.selection.nodes.insert(a);
    let effects = edit(&mut engine);
    assert_eq!(effects.events, [CanvasEvent::EditRequested(a)]);
    assert!(effects.changes().is_empty() && !effects.needs_tick);
    engine.view.selection.nodes.insert(b);
    assert!(edit(&mut engine).events.is_empty());
}

fn drag_move<N>(engine: &mut CanvasEngine, store: &GraphStore<N>, pos: ViewPoint) {
    let effects = engine.session.on_pointer_move(
        store,
        &mut engine.view,
        pos,
        VIEWPORT,
        &store.policy(),
        None,
    );
    assert!(effects.needs_redraw);
}

#[test]
fn sibling_gap_normalizes_dense_orders_and_keeps_multi_selection_order() {
    let mut graph = Graph::new();
    let parent = graph.add_node(card(1, 40.0, 80.0));
    let other_parent = graph.add_node(card(2, 40.0, 300.0));
    let upper = graph.add_node(card(3, 310.0, 100.0).with_branch_parent(parent, 0));
    let lower = graph.add_node(card(4, 310.0, 176.0).with_branch_parent(parent, 1));
    let same_parent = graph.add_node(card(5, 610.0, 280.0).with_branch_parent(parent, 2));
    let later = graph.add_node(card(6, 610.0, 400.0).with_branch_parent(other_parent, 20));
    let earlier = graph.add_node(card(7, 610.0, 340.0).with_branch_parent(other_parent, 10));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    let gap = ViewPoint::new(350.0, 160.0);
    start_drag(
        &mut engine,
        &store,
        same_parent,
        ViewPoint::new(650.0, 300.0),
    );
    drag_move(&mut engine, &store, gap);
    let preview = engine.session.drop_preview(&store, &engine.view).unwrap();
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
    let effects = release(&mut engine, &store, gap);
    assert!(effects.batch.changes.iter().any(|change| matches!(
        change,
        GraphChange::ReorderSiblings { parent: Some(p), ordered_nodes }
            if *p == parent && ordered_nodes == &[upper, same_parent, lower]
    )));
    assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
    assert_eq!(
        engine.view.branch_children(Some(parent)),
        &[upper, same_parent, lower]
    );

    store
        .move_nodes([
            (same_parent, CanvasPoint::new(310.0, 176.0)),
            (lower, CanvasPoint::new(310.0, 248.0)),
        ])
        .unwrap();
    engine.sync(&store);
    engine
        .view
        .selection
        .select_node(earlier, SelectionMode::Replace);
    engine.view.selection.select_node(later, SelectionMode::Add);
    start_drag(&mut engine, &store, later, ViewPoint::new(650.0, 420.0));
    drag_move(&mut engine, &store, gap);
    let effects = release(&mut engine, &store, ViewPoint::new(350.0, 230.0));
    assert!(
        !effects
            .changes()
            .iter()
            .any(|change| matches!(change, GraphChange::ReorderSiblings { .. }))
    );
    assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
    let siblings = engine.view.branch_children(Some(parent));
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
    assert!(engine.view.branch_children(Some(other_parent)).is_empty());
}

#[test]
fn gap_requires_document_adjacency_after_excluding_dragged_siblings() {
    let mut graph = Graph::new();
    let parent = graph.add_node(card(1, 40.0, 80.0));
    let top = graph.add_node(card(2, 310.0, 100.0).with_branch_parent(parent, -10));
    let middle = graph.add_node(card(3, 610.0, 300.0).with_branch_parent(parent, 0));
    let bottom = graph.add_node(card(4, 310.0, 176.0).with_branch_parent(parent, 10));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let point = CanvasPoint::new(350.0, 160.0);
    assert_eq!(
        evaluate_drop_zone(
            &store,
            &engine.view,
            point,
            &Default::default(),
            DropZoneConfig::default()
        ),
        DropPreview::canvas(point),
    );

    let gap = ViewPoint::new(point.x, point.y);
    start_drag(&mut engine, &store, middle, ViewPoint::new(650.0, 320.0));
    drag_move(&mut engine, &store, gap);
    assert!(matches!(
        engine.session.drop_preview(&store, &engine.view).unwrap().intent,
        DropIntent::InsertSibling { before_node: Some(before), after_node: Some(after), .. }
            if before == top && after == bottom
    ));
    let effects = release(&mut engine, &store, gap);
    assert!(matches!(effects.changes(), [GraphChange::MoveNodes(_)]));
    let previous_topology = store.revisions().topology;
    assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
    assert_eq!(store.revisions().topology, previous_topology);
    assert_eq!(
        engine.view.branch_children(Some(parent)),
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
        evaluate_drop_zone(
            source,
            view,
            point,
            &Default::default(),
            DropZoneConfig::default(),
        )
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
    let mut config = DropZoneConfig::default();
    config.enable_merge = false;
    config.enable_branch_reparent = false;
    let probe = |config| evaluate_drop_zone(&graph, &view, point, &Default::default(), config);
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
    config.enable_merge = true;
    assert_eq!(
        probe(config).intent,
        DropIntent::MergeInto { target: foreground }
    );
}

#[test]
fn branch_and_container_targets_are_excluded_on_their_own_axes() {
    for branch_descendant in [true, false] {
        let mut graph = Graph::new();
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
        let mut config = InteractionConfig::default();
        config.carry_branch_subtree = false;
        config.carry_container_members = false;
        let mut engine = CanvasEngine::new(config);
        engine.sync(&store);
        let destination = ViewPoint::new(470.0, 160.0);
        start_drag(&mut engine, &store, dragged, ViewPoint::new(170.0, 160.0));
        drag_move(&mut engine, &store, destination);
        let expected = if branch_descendant {
            DropIntent::InsideContainer { container: frame }
        } else {
            DropIntent::Canvas {
                pos: CanvasPoint::new(470.0, 160.0),
            }
        };
        assert_eq!(
            engine
                .session
                .drop_preview(&store, &engine.view)
                .unwrap()
                .intent,
            expected
        );
        let effects = release(&mut engine, &store, destination);
        assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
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
        let mut graph = Graph::new();
        let target = graph.add_node(card(1, 300.0, 100.0));
        let above = graph.add_node(card(2, 420.0, 100.0).with_branch_parent(target, 0));
        let below = graph.add_node(card(3, 420.0, 176.0).with_branch_parent(target, 100));
        let root = graph.add_node(card(4, 120.0, 280.0));
        let intermediate = graph.add_node(card(5, 220.0, 280.0).with_branch_parent(root, 0));
        let leaf = graph.add_node(card(6, 320.0, 280.0).with_branch_parent(intermediate, 0));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::default();
        engine.sync(&store);
        engine
            .view
            .selection
            .select_node(root, SelectionMode::Replace);
        engine.view.selection.select_node(leaf, SelectionMode::Add);
        start_drag(&mut engine, &store, root, ViewPoint::new(160.0, 300.0));
        let destination = if insert_sibling {
            ViewPoint::new(460.0, 158.0)
        } else {
            ViewPoint::new(371.0, 120.0)
        };
        drag_move(&mut engine, &store, destination);
        let effects = release(&mut engine, &store, destination);
        assert!(matches!(effects.changes(), [
            GraphChange::MoveNodes(moves),
            GraphChange::ReparentBranch { node, parent: Some(parent), sibling_order, side },
        ] if moves.len() == 3 && *node == root && *parent == target
            && (*sibling_order, *side) == if insert_sibling { (50, None) } else { (110, Some(BranchSide::Right)) }
        ));
        assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
        let expected: &[_] = if insert_sibling {
            &[above, root, below]
        } else {
            &[above, below, root]
        };
        assert_eq!(engine.view.branch_children(Some(target)), expected);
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
        let mut graph = Graph::new();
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
        let mut engine = CanvasEngine::default();
        engine.sync(&store);
        start_drag(&mut engine, &store, dragged, ViewPoint::new(650.0, 300.0));
        let destination = ViewPoint::new(350.0, if append { 138.0 } else { 102.0 });
        drag_move(&mut engine, &store, destination);
        let effects = release(&mut engine, &store, destination);
        let expected = if append {
            [neighbor, dragged]
        } else {
            [dragged, neighbor]
        };
        assert_eq!(effects.changes().iter().any(|change| matches!(change,
            GraphChange::ReorderSiblings { parent: Some(id), ordered_nodes } if *id == parent && ordered_nodes == &expected
        )), exhausted);
        assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
        assert_eq!(engine.view.branch_children(Some(parent)), &expected);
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
        let mut graph = Graph::new();
        let frame = graph.add_node(Node::container_frame("frame", bounds, ()));
        let member = graph.add_node(
            card(1, 130.0, 140.0)
                .with_container(frame)
                .with_extent(extent)
                .with_expand_container(detached),
        );
        let mut store = GraphStore::new(graph);
        let mut config = InteractionConfig::default();
        config.drop_zone.enable_container_drop = enabled;
        let mut engine = CanvasEngine::new(config);
        engine.sync(&store);
        start_drag(&mut engine, &store, member, ViewPoint::new(170.0, 160.0));
        let pos = ViewPoint::new(release_x, 160.0);
        drag_move(&mut engine, &store, pos);
        let effects = release(&mut engine, &store, pos);
        assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
        assert_eq!(
            store.node(member).unwrap().container,
            (!detached).then_some(frame)
        );
        assert_eq!(engine.view.node_rect(&store, frame), Some(bounds));
        if extent == NodeExtent::Rect(bounds) {
            assert_eq!(
                engine.view.node_rect(&store, member).unwrap().right(),
                bounds.right()
            );
        }
    }
}

#[test]
fn selected_cards_detach_independently_using_their_final_centers() {
    let mut graph = Graph::new();
    let bounds = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(300.0, 200.0),
    );
    let frame = graph.add_node(Node::container_frame("frame", bounds, ()));
    let stays = graph.add_node(card(1, 130.0, 140.0).with_container(frame));
    let leaves = graph.add_node(card(2, 300.0, 140.0).with_container(frame));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    engine
        .view
        .selection
        .select_node(stays, SelectionMode::Replace);
    engine
        .view
        .selection
        .select_node(leaves, SelectionMode::Add);
    start_drag(&mut engine, &store, leaves, ViewPoint::new(340.0, 160.0));
    let destination = ViewPoint::new(440.0, 160.0);
    drag_move(&mut engine, &store, destination);
    let effects = release(&mut engine, &store, destination);
    assert!(matches!(effects.changes(), [
        GraphChange::MoveNodes(moves),
        GraphChange::SetContainer { node, container: None },
    ] if moves.len() == 2 && *node == leaves));
    assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
    assert_eq!(store.node(stays).unwrap().container, Some(frame));
    assert_eq!(store.node(leaves).unwrap().container, None);
}

#[test]
fn reassignment_expands_only_the_new_container() {
    let mut graph = Graph::new();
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
    let mut config = InteractionConfig::default();
    config.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(config);
    engine.sync(&store);
    start_drag(&mut engine, &store, member, ViewPoint::new(170.0, 160.0));
    let destination = ViewPoint::new(690.0, 160.0);
    drag_move(&mut engine, &store, destination);
    let effects = release(&mut engine, &store, destination);
    assert!(matches!(effects.changes(), [
        GraphChange::MoveNodes(_),
        GraphChange::SetContainer { node, container: Some(frame) },
        GraphChange::ResizeNode { node: expanded, .. },
    ] if *node == member && *frame == second && *expanded == second));
    assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
    assert_eq!(store.node(member).unwrap().container, Some(second));
    assert_eq!(engine.view.node_rect(&store, first), Some(first_bounds));
    assert_eq!(
        engine.view.node_rect(&store, second).unwrap().right(),
        746.0
    );
}

#[test]
fn delta_refreshes_routes_anchored_to_a_moved_collapsed_proxy() {
    let mut graph: Graph = Graph::new();
    let folded = graph.add_node(card(1, 100.0, 100.0).with_collapsed(true));
    let hidden = graph.add_node(card(2, 250.0, 100.0).with_branch_parent(folded, 0));
    let peer = graph.add_node(card(3, 500.0, 100.0));
    let edge = graph.add_edge(Edge::between_nodes(hidden, peer).with_id(EdgeId::from_u64(1)));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.refresh_routes(&store);
    let before = view.edge_route(edge).unwrap().endpoints;
    assert!(view.edge_route(edge).unwrap().proxied);
    view.ensure_content_bounds_cached();

    store
        .move_nodes([(folded, CanvasPoint::new(180.0, 100.0))])
        .unwrap();
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(folded);
    view.sync_delta(&store, &delta);
    view.refresh_routes(&store);

    let mut fresh = CanvasView::new();
    fresh.sync_graph(&store);
    fresh.refresh_routes(&store);
    assert_ne!(fresh.edge_route(edge).unwrap().endpoints, before);
    assert_eq!(
        view.edge_route(edge).unwrap().path,
        fresh.edge_route(edge).unwrap().path
    );
    assert_eq!(
        view.content_bounds(&store, false),
        fresh.content_bounds(&store, false)
    );
}

#[test]
fn active_proxy_recovers_without_a_valid_resting_path() {
    let mut graph: Graph = Graph::new();
    let folded = graph.add_node(card(1, -2.0e38, 100.0).with_collapsed(true));
    let hidden = graph.add_node(card(2, 250.0, 100.0).with_branch_parent(folded, 0));
    let peer = graph.add_node(card(3, 2.0e38, 100.0));
    let edge =
        graph.add_edge(Edge::between_nodes(hidden, peer).with_route(EdgeRoute::mindmap_branch()));
    let mut engine = CanvasEngine::default();
    engine.sync(&graph);
    engine.view.refresh_routes(&graph);
    assert!(engine.view.edge_route(edge).is_none());

    assert!(engine.session.layout_animator_mut().animate_node(
        folded,
        CanvasPoint::new(0.0, 100.0),
        CanvasPoint::new(-2.0e38, 100.0),
    ));
    let options = RenderLayoutOptions::default().with_viewport_size(VIEWPORT);
    let (presentation, _) = engine.plan_frame(&graph, &GraphPolicy::default(), options);
    let paint = engine.plan_edges(&graph, VIEWPORT, &presentation);
    assert!(matches!(paint.resting_edges.as_slice(), [item]
        if item.edge == edge && item.proxied && matches!(&item.path, EdgePathRef::Dynamic(path) if path.is_finite())));
}

#[test]
fn live_proxy_bends_move_only_when_both_document_endpoints_move() {
    for (carry_descendant, waypointed) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let mut graph = Graph::new();
        let folded = graph.add_node(card(1, 100.0, 100.0).with_collapsed(true));
        let first = graph.add_node(card(2, 240.0, 100.0).with_branch_parent(folded, 0));
        let other = graph.add_node(card(3, 600.0, 200.0));
        let bend = CanvasPoint::new(280.0, 170.0);
        let edge = Edge::between_nodes(first, other).with_kind(EdgeKind::Reference);
        let edge = graph.add_edge(if waypointed {
            edge.with_route(EdgeRoute::Polyline)
                .with_waypoints(vec![bend])
        } else {
            edge.with_route(EdgeRoute::orthogonal().with_center(Some(bend)))
        });
        let mut store = GraphStore::new(graph);
        let mut config = InteractionConfig::default();
        config.carry_branch_subtree = carry_descendant;
        config.alignment_snap_px = None;
        let mut engine = CanvasEngine::new(config);
        engine.sync(&store);
        engine
            .view
            .selection
            .select_node(folded, SelectionMode::Replace);
        engine.view.selection.select_node(other, SelectionMode::Add);
        start_drag(&mut engine, &store, folded, ViewPoint::new(140.0, 120.0));
        let destination = ViewPoint::new(200.0, 205.0);
        drag_move(&mut engine, &store, destination);
        let presentation = engine.session.presentation(&store, &engine.view);
        assert_eq!(
            presentation.dragging_nodes.contains(&first),
            carry_descendant
        );
        let plan = engine.plan_edges(&store, VIEWPORT, &presentation);
        let item = plan
            .resting_edges
            .iter()
            .find(|item| item.edge == edge)
            .unwrap();
        assert!(item.proxied);
        let EdgePathRef::Dynamic(preview) = &item.path else {
            panic!("Proxy anchors must move with their displayed nodes");
        };
        assert_eq!(
            preview.sample(EdgePathAnchor::Source).unwrap().point,
            CanvasPoint::new(240.0, 205.0),
        );
        let effects = release(&mut engine, &store, destination);
        assert_eq!(effects.changes().iter().any(|change| matches!(change, GraphChange::SetEdgeRoute { edge: changed, .. } if *changed == edge)), carry_descendant);
        assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
        engine.view.refresh_routes(&store);
        assert_eq!(preview, &engine.view.edge_route(edge).unwrap().path);
        let actual_bend = if carry_descendant {
            bend + presentation.drag_delta
        } else {
            bend
        };
        let persisted = store.edge(edge).unwrap();
        if waypointed {
            assert_eq!(persisted.waypoints.as_ref(), &[actual_bend]);
        } else {
            assert_eq!(persisted.route.center(), Some(actual_bend));
        }
    }
}

#[test]
fn phase_b_includes_a_live_bend_when_only_the_hidden_document_endpoints_move() {
    let mut graph: Graph = Graph::new();
    let left = graph.add_node(card(1, 1200.0, 100.0).with_collapsed(true));
    let right = graph.add_node(card(2, 1700.0, 100.0).with_collapsed(true));
    let first = graph.add_node(card(3, 1400.0, 240.0).with_branch_parent(left, 0));
    let second = graph.add_node(card(4, 1560.0, 240.0).with_branch_parent(right, 0));
    let bend = CanvasPoint::new(1500.0, 220.0);
    let edge = graph.add_edge(
        Edge::between_nodes(first, second)
            .with_route(EdgeRoute::Polyline)
            .with_waypoints(vec![bend]),
    );
    let mut engine = CanvasEngine::default();
    engine.sync(&graph);
    let mut presentation = InteractionPresentation::default();
    let idle = engine.plan_edges(&graph, VIEWPORT, &presentation);
    assert!(idle.resting_edges.is_empty() && idle.elevated_edges.is_empty());
    presentation.dragging_nodes.extend([first, second]);
    presentation.drag_delta = CanvasPoint::new(-900.0, 0.0);
    let plan = engine.plan_edges(&graph, VIEWPORT, &presentation);
    assert_eq!(plan.resting_edges.len(), 1);
    let item = &plan.resting_edges[0];
    assert_eq!(item.edge, edge);
    assert!(item.proxied);
    let EdgePathRef::Dynamic(path) = &item.path else {
        panic!("The moving document endpoints must update the bend");
    };
    assert_eq!(
        path.commands,
        [
            PathCommand::MoveTo(CanvasPoint::new(1280.0, 120.0)),
            PathCommand::LineTo(bend + presentation.drag_delta),
            PathCommand::LineTo(CanvasPoint::new(1700.0, 120.0)),
        ]
    );
}

#[test]
fn parallel_routes_keep_distinct_centerlines_for_opposite_directions() {
    for route in [
        EdgeRoute::Straight,
        EdgeRoute::bezier(),
        EdgeRoute::orthogonal(),
        EdgeRoute::smooth_step(),
        EdgeRoute::mindmap_branch(),
        EdgeRoute::Polyline,
    ] {
        for (x, y) in [(500.0, 100.0), (100.0, 500.0)] {
            for waypointed in [false, true] {
                let mut graph: Graph = Graph::new();
                let a = graph.add_node(card(1, 100.0, 100.0));
                let b = graph.add_node(card(2, x, y));
                let mut forward = Edge::between_nodes(a, b)
                    .with_route(route)
                    .with_id(EdgeId::from_u64(1));
                let mut reverse = Edge::between_nodes(b, a)
                    .with_route(route)
                    .with_id(EdgeId::from_u64(2));
                if waypointed {
                    let waypoint = if y == 100.0 {
                        CanvasPoint::new(340.0, 120.0)
                    } else {
                        CanvasPoint::new(140.0, 320.0)
                    };
                    forward.waypoints.push(waypoint);
                    reverse.waypoints.push(waypoint);
                }
                let forward = graph.add_edge(forward);
                let reverse = graph.add_edge(reverse);
                let mut view = CanvasView::new();
                view.sync_graph(&graph);
                let visible = view.visible_edge_ids(
                    &graph,
                    ViewRect::new(ViewPoint::default(), VIEWPORT),
                    None,
                );
                assert_eq!(visible, [forward, reverse]);
                let first = view.edge_route(forward).unwrap();
                let second = view.edge_route(reverse).unwrap();
                assert_eq!(first.endpoints.source, second.endpoints.target);
                assert_eq!(first.endpoints.target, second.endpoints.source);
                for progress in [0.25, 0.5, 0.75] {
                    let a = first
                        .path
                        .sample(EdgePathAnchor::Progress(progress))
                        .unwrap()
                        .point;
                    let b = second
                        .path
                        .sample(EdgePathAnchor::Progress(1.0 - progress))
                        .unwrap()
                        .point;
                    let separation = if y == 100.0 {
                        (a.y - b.y).abs()
                    } else {
                        (a.x - b.x).abs()
                    };
                    assert!(
                        separation >= 2.0,
                        "{route:?}, x={x}, y={y}, waypointed={waypointed}, progress={progress}, {a:?} {b:?}"
                    );
                }
            }
        }
    }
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
    let mut engine = CanvasEngine::default();
    let empty: Graph = Graph::new();
    let excluded = Default::default();
    let mut config = DropZoneConfig::default();
    let gap = CanvasPoint::new(302.0, 110.0);
    assert_eq!(
        evaluate_drop_zone(&empty, &engine.view, gap, &excluded, config).intent,
        DropIntent::Canvas { pos: gap }
    );
    engine.sync(&graph);
    let center = CanvasPoint::new(300.25, 100.25);
    assert_eq!(
        evaluate_drop_zone(&graph, &engine.view, center, &excluded, config).intent,
        DropIntent::MergeInto { target: upper }
    );
    for zoom in [0.001, 1024.0] {
        engine.view.viewport = ViewportTransform::new(CanvasPoint::default(), zoom).unwrap();
        let screen = engine.view.viewport.screen_point_for_canvas(gap).unwrap();
        engine
            .session
            .on_external_drag_enter(&graph, &engine.view, screen, None);
        let preview = engine.session.drop_preview(&graph, &engine.view).unwrap();
        assert!(matches!(preview.intent, DropIntent::InsertSibling {
            before_node: Some(a), after_node: Some(b), indicator_start, indicator_end, ..
        } if a == upper && b == lower && indicator_start.y == 110.25 && indicator_end.y == 110.25));
        engine.session.on_external_drag_cancel();
    }
    let excluded = [parent].into_iter().collect();
    assert_eq!(
        evaluate_drop_zone(&graph, &engine.view, gap, &excluded, config).intent,
        DropIntent::Canvas { pos: gap }
    );
    config.gap_probe_margin = 1.0;
    assert_eq!(
        evaluate_drop_zone(&graph, &engine.view, gap, &Default::default(), config).intent,
        DropIntent::Canvas { pos: gap }
    );
}

#[test]
fn mindmap_branches_follow_each_anchor_side() {
    let source = CanvasPoint::new(300.0, 300.0);
    for (from, to, target, outward, arrival) in [
        (
            HandlePosition::Right,
            HandlePosition::Left,
            CanvasPoint::new(550.0, 370.0),
            CanvasPoint::new(1.0, 0.0),
            CanvasPoint::new(1.0, 0.0),
        ),
        (
            HandlePosition::Left,
            HandlePosition::Right,
            CanvasPoint::new(50.0, 370.0),
            CanvasPoint::new(-1.0, 0.0),
            CanvasPoint::new(-1.0, 0.0),
        ),
        (
            HandlePosition::Bottom,
            HandlePosition::Top,
            CanvasPoint::new(370.0, 550.0),
            CanvasPoint::new(0.0, 1.0),
            CanvasPoint::new(0.0, 1.0),
        ),
        (
            HandlePosition::Top,
            HandlePosition::Bottom,
            CanvasPoint::new(370.0, 50.0),
            CanvasPoint::new(0.0, -1.0),
            CanvasPoint::new(0.0, -1.0),
        ),
        (
            HandlePosition::Right,
            HandlePosition::Top,
            CanvasPoint::new(550.0, 550.0),
            CanvasPoint::new(1.0, 0.0),
            CanvasPoint::new(0.0, 1.0),
        ),
    ] {
        let endpoints = EdgePosition {
            source: EdgeEndpointPosition {
                point: source,
                position: from,
            },
            target: EdgeEndpointPosition {
                point: target,
                position: to,
            },
        };
        let path = resolve_edge_path(EdgeRoute::mindmap_branch(), endpoints).unwrap();
        assert!(path.is_finite());
        let start = path.sample(EdgePathAnchor::Source).unwrap();
        let end = path.sample(EdgePathAnchor::Target).unwrap();
        assert_eq!((start.point, start.tangent), (source, outward));
        assert_eq!((end.point, end.tangent), (target, arrival));
        for lane in [-11.0, 11.0] {
            let offset =
                resolve_edge_path_ex(EdgeRoute::mindmap_branch(), endpoints, &[], lane).unwrap();
            assert_eq!(offset.sample(EdgePathAnchor::Source).unwrap(), start);
            assert_eq!(offset.sample(EdgePathAnchor::Target).unwrap(), end);
            assert!((offset.label.point.distance_to(path.label.point) - lane.abs()).abs() < 0.001);
        }

        let underlined = resolve_edge_path(
            EdgeRoute::MindmapBranch {
                curvature: 0.45,
                underline: true,
            },
            endpoints,
        )
        .unwrap();
        if matches!(to, HandlePosition::Left | HandlePosition::Right) {
            assert_eq!(
                underlined.commands.last(),
                Some(&PathCommand::LineTo(target.offset(arrival.scale(16.0))))
            );
        } else {
            assert_eq!(underlined.commands, path.commands);
        }
    }
}

#[test]
fn parallel_waypoint_routes_separate_each_leg_of_a_dogleg() {
    let endpoints = EdgePosition {
        source: EdgeEndpointPosition {
            point: CanvasPoint::new(180.0, 120.0),
            position: HandlePosition::Right,
        },
        target: EdgeEndpointPosition {
            point: CanvasPoint::new(500.0, 120.0),
            position: HandlePosition::Left,
        },
    };
    let bends = [
        CanvasPoint::new(220.0, 120.0),
        CanvasPoint::new(220.0, 320.0),
        CanvasPoint::new(440.0, 320.0),
        CanvasPoint::new(440.0, 120.0),
    ];
    for route in [
        EdgeRoute::Straight,
        EdgeRoute::bezier(),
        EdgeRoute::orthogonal(),
        EdgeRoute::smooth_step(),
        EdgeRoute::mindmap_branch(),
        EdgeRoute::Polyline,
    ] {
        for offset in [-8.0, 8.0] {
            let path = resolve_edge_path_ex(route, endpoints, &bends, offset).unwrap();
            if route == EdgeRoute::orthogonal() {
                let mut previous = endpoints.source.point;
                for command in &path.commands {
                    let (PathCommand::LineTo(point) | PathCommand::MoveTo(point)) = command else {
                        panic!("Orthogonal route contains a curve");
                    };
                    assert!(point.x == previous.x || point.y == previous.y);
                    previous = *point;
                }
            }
            let distance = |point| {
                edge_path_distance(&path, point, EdgeHitTestOptions::default())
                    .unwrap()
                    .unwrap()
            };
            for point in [
                CanvasPoint::new(220.0 - offset, 220.0),
                CanvasPoint::new(330.0, 320.0 + offset),
                CanvasPoint::new(440.0 + offset, 220.0),
            ] {
                assert!(
                    distance(point) < 0.01,
                    "{route:?}, lane {offset}, point {point:?}"
                );
            }
        }
    }
}

#[test]
fn parallel_edges_using_the_same_ports_keep_separate_paths() {
    let mut graph: Graph = Graph::new();
    let start = graph.add_node(card(1, 100.0, 100.0));
    let end = graph.add_node(card(2, 500.0, 100.0));
    let from = graph
        .add_port(Port::new(start, "out", PortDirection::Out).with_capacity(PortCapacity::Multi));
    let to =
        graph.add_port(Port::new(end, "in", PortDirection::In).with_capacity(PortCapacity::Multi));
    let edge = |id| {
        Edge::between_ports(start, from, end, to)
            .with_id(EdgeId::from_u64(id))
            .with_route(EdgeRoute::Straight)
    };
    let first = graph.add_edge(edge(1));
    let second = graph.add_edge(edge(2));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.refresh_routes(&graph);
    let first = view.edge_route(first).unwrap();
    let second = view.edge_route(second).unwrap();
    assert_eq!(first.endpoints, second.endpoints);
    assert!(
        first
            .path
            .sample(EdgePathAnchor::Center)
            .unwrap()
            .point
            .distance_to(second.path.sample(EdgePathAnchor::Center).unwrap().point)
            > 2.0
    );
}

#[test]
fn distinct_port_pairs_use_no_lanes_until_their_anchors_proxy_to_the_same_node() {
    let mut graph: Graph = Graph::new();
    let folded = graph.add_node(card(1, 60.0, 100.0));
    let start = graph.add_node(card(2, 210.0, 100.0).with_branch_parent(folded, 0));
    let end = graph.add_node(card(3, 550.0, 100.0));
    let first_port = graph.add_port(Port::new(start, "upper", PortDirection::Out));
    let second_port = graph.add_port(Port::new(start, "lower", PortDirection::Out));
    let to =
        graph.add_port(Port::new(end, "in", PortDirection::In).with_capacity(PortCapacity::Multi));
    let first = graph.add_edge(
        Edge::between_ports(start, first_port, end, to)
            .with_id(EdgeId::from_u64(1))
            .with_route(EdgeRoute::Straight),
    );
    let second = graph.add_edge(
        Edge::between_ports(start, second_port, end, to)
            .with_id(EdgeId::from_u64(2))
            .with_route(EdgeRoute::Straight),
    );
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let port_measurement = |id, y| MeasuredPort {
        id,
        rect_in_node: CanvasRect::new(CanvasPoint::new(72.0, y), CanvasSize::new(8.0, 8.0)),
        side: HandlePosition::Right,
    };
    assert!(view.set_node_geometry(
        &graph,
        start,
        view.node_rect(&graph, start).unwrap(),
        Some(&[
            port_measurement(first_port, 4.0),
            port_measurement(second_port, 28.0)
        ]),
        MeasurementKind::Canonical,
    ));
    view.refresh_routes(&graph);
    for edge in [first, second] {
        let route = view.edge_route(edge).unwrap();
        assert_eq!(
            route.path,
            resolve_edge_path(EdgeRoute::Straight, route.endpoints).unwrap()
        );
    }
    assert_ne!(
        view.edge_route(first).unwrap().endpoints.source,
        view.edge_route(second).unwrap().endpoints.source
    );

    assert!(view.set_view_collapsed(&graph, folded, Some(true)));
    view.refresh_routes(&graph);
    let first_path = view.edge_route(first).unwrap();
    let second_path = view.edge_route(second).unwrap();
    assert!(first_path.proxied && second_path.proxied);
    assert_eq!(first_path.endpoints, second_path.endpoints);
    assert!(
        first_path
            .path
            .label
            .point
            .distance_to(second_path.path.label.point)
            > 2.0
    );

    assert!(view.set_view_collapsed(&graph, folded, Some(false)));
    view.refresh_routes(&graph);
    for edge in [first, second] {
        let route = view.edge_route(edge).unwrap();
        assert_eq!(route.path.commands.len(), 2);
    }
    graph.edges.get_mut(&second).unwrap().source_anchor = EdgeAnchor::Port(first_port);
    let mut delta = GraphDelta::default();
    delta.dirty_edges.push(second);
    view.sync_delta(&graph, &delta);
    view.refresh_routes(&graph);
    assert_eq!(
        view.edge_route(first).unwrap().endpoints,
        view.edge_route(second).unwrap().endpoints
    );
    assert_ne!(
        view.edge_route(first).unwrap().path,
        view.edge_route(second).unwrap().path
    );
}

#[test]
fn parallel_step_bend_handles_stay_on_the_editable_leg() {
    for route in [EdgeRoute::orthogonal(), EdgeRoute::smooth_step()] {
        let mut graph: Graph = Graph::new();
        let source = graph.add_node(card(1, 100.0, 100.0));
        let target = graph.add_node(card(2, 500.0, 260.0));
        let center = CanvasPoint::new(260.0, 200.0);
        let route = route.with_center(Some(center));
        let mut engine = CanvasEngine::default();
        let edges = [1, 2].map(|id| {
            graph.add_edge(
                Edge::with_anchors(
                    source,
                    EdgeAnchor::NodeSide {
                        side: HandlePosition::Right,
                        ratio: 0.5,
                    },
                    target,
                    EdgeAnchor::NodeSide {
                        side: HandlePosition::Left,
                        ratio: 0.5,
                    },
                    (),
                )
                .with_id(EdgeId::from_u64(id))
                .with_route(route),
            )
        });
        engine.sync(&graph);
        for edge in edges {
            engine.view.selection.select_edge(edge, SelectionMode::Add);
        }
        let (_, layout) = engine.plan_frame(
            &graph,
            &GraphPolicy::default(),
            RenderLayoutOptions::default().with_viewport_size(VIEWPORT),
        );
        for (edge, expected_x) in edges.into_iter().zip([271.0, 249.0]) {
            let item = layout
                .bend_handles
                .iter()
                .find(|item| item.edge == edge)
                .unwrap();
            assert_eq!(item.screen_pos, ViewPoint::new(expected_x, 200.0));
            let path = &engine.view.edge_route(edge).unwrap().path;
            assert!(
                edge_path_distance(
                    path,
                    CanvasPoint::new(expected_x, 200.0),
                    EdgeHitTestOptions::default()
                )
                .unwrap()
                .unwrap()
                    < 0.01
            );
            assert_ne!(
                path.sample(EdgePathAnchor::Center).unwrap().point,
                path.label.point
            );
        }
    }
}

#[test]
fn short_orthogonal_leads_do_not_backtrack_past_the_anchors() {
    let source = CanvasPoint::new(180.0, 120.0);
    let target = CanvasPoint::new(182.0, 320.0);
    let endpoints = EdgePosition {
        source: EdgeEndpointPosition {
            point: source,
            position: HandlePosition::Right,
        },
        target: EdgeEndpointPosition {
            point: target,
            position: HandlePosition::Left,
        },
    };
    let waypoints = [
        CanvasPoint::new(181.0, 120.0),
        CanvasPoint::new(181.0, 320.0),
    ];
    for route in [
        EdgeRoute::Orthogonal {
            offset: 1.0,
            step_position: 0.5,
            center: None,
        },
        EdgeRoute::SmoothStep {
            offset: 1.0,
            step_position: 0.5,
            border_radius: 5.0,
            center: None,
        },
    ] {
        for bends in [&[][..], &waypoints[..]] {
            for offset in [-45.0, 45.0] {
                let path = resolve_edge_path_ex(route, endpoints, bends, offset).unwrap();
                let bounds = path.conservative_bounds().unwrap();
                assert!(
                    bounds.left() >= source.x && bounds.right() <= target.x,
                    "{path:?}"
                );
                let start = path.sample(EdgePathAnchor::Source).unwrap();
                let end = path.sample(EdgePathAnchor::Target).unwrap();
                assert_eq!((start.point, end.point), (source, target));
                assert_eq!(start.tangent, CanvasPoint::new(1.0, 0.0));
                assert_eq!(end.tangent, CanvasPoint::new(1.0, 0.0));
            }
        }
    }
}

fn assert_delta_parity<S: GraphSource>(
    view: &mut CanvasView,
    source: &S,
    before: ViewState,
    delta: &GraphDelta,
) {
    view.ensure_content_bounds_cached();
    view.sync_delta(source, delta);
    let mut fresh = CanvasView::new();
    fresh.restore_state(before, source);
    assert_eq!(view.save_state(), fresh.save_state());
    assert_eq!(
        view.ensure_content_bounds_cached(),
        fresh.ensure_content_bounds_cached()
    );
    assert_eq!(
        view.build_outline_projection(),
        fresh.build_outline_projection()
    );
    let region = ViewRect::new(
        ViewPoint::new(-1500.0, -1500.0),
        ViewSize::new(4000.0, 4000.0),
    );
    assert_eq!(
        view.visible_nodes(source, region, 0.0),
        fresh.visible_nodes(source, region, 0.0)
    );
    let edges = view.visible_edge_ids(source, region, None);
    assert_eq!(edges, fresh.visible_edge_ids(source, region, None));
    for edge in edges {
        let actual = view.edge_route(edge).unwrap();
        let expected = fresh.edge_route(edge).unwrap();
        assert_eq!(actual.path, expected.path, "edge {edge}");
        assert_eq!(actual.endpoints, expected.endpoints, "edge {edge}");
        assert_eq!(actual.proxied, expected.proxied, "edge {edge}");
    }
}

#[test]
fn edge_deltas_keep_parallel_routes_and_selection_in_sync() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100.0, 100.0));
    let b = graph.add_node(card(2, 500.0, 100.0));
    let overlap = graph.add_node(card(3, 100.0, 100.0));
    let first = graph.add_edge(Edge::between_nodes(a, b).with_id(EdgeId::from_u64(1)));
    let second = EdgeId::from_u64(2);
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    assert!(view.bring_to_front(a));
    view.refresh_routes(&graph);
    let single = view.edge_route(first).unwrap().path.clone();

    let state = view.save_state();
    graph.add_edge(Edge::between_nodes(b, a).with_id(second));
    let mut delta = GraphDelta::default();
    delta.dirty_edges.push(second);
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert_ne!(view.edge_route(first).unwrap().path, single);

    view.selection.select_edge(second, SelectionMode::Replace);
    let state = view.save_state();
    graph.edges.get_mut(&second).unwrap().hidden = true;
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert!(view.selection.edges.is_empty());
    assert!(view.edge_route(second).is_none());
    assert_eq!(view.edge_route(first).unwrap().path, single);

    let state = view.save_state();
    let edge = graph.edges.get_mut(&second).unwrap();
    edge.hidden = false;
    edge.interaction_width = Some(200.0);
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert_eq!(
        view.pick_edge(&graph, ViewPoint::new(350.0, 185.0), 2.0),
        Some(second)
    );
    view.selection.select_edge(second, SelectionMode::Replace);
    let state = view.save_state();
    graph.edges.remove(&second);
    delta.dirty_edges.clear();
    delta.removed_edges.push(second);
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert_eq!(view.edge_route(first).unwrap().path, single);
    assert!(view.selection.is_empty());
    assert_eq!(
        view.pick_node(&graph, ViewPoint::new(120.0, 120.0)),
        Some(a)
    );
    assert!(view.bring_to_front(overlap));
    assert_eq!(
        view.pick_node(&graph, ViewPoint::new(120.0, 120.0)),
        Some(overlap)
    );
}

#[test]
fn measured_ports_survive_sub_tolerance_size_changes_in_both_sync_paths() {
    let mut graph: Graph = Graph::new();
    let start = graph.add_node(card(1, 100.0, 100.0));
    let end = graph.add_node(card(2, 550.0, 100.0));
    let port = graph.add_port(Port::new(start, "out", PortDirection::Out));
    let edge = graph.add_edge(Edge::with_anchors(
        start,
        EdgeAnchor::Port(port),
        end,
        EdgeAnchor::default(),
        (),
    ));
    let mut store = GraphStore::new(graph);
    let mut incremental = CanvasView::new();
    incremental.sync_graph(&store);
    let measurement = MeasuredPort {
        id: port,
        rect_in_node: CanvasRect::new(CanvasPoint::new(70.0, 3.0), CanvasSize::new(8.0, 8.0)),
        side: HandlePosition::Right,
    };
    assert!(incremental.set_node_geometry(
        &store,
        start,
        incremental.node_rect(&store, start).unwrap(),
        Some(&[measurement]),
        MeasurementKind::Canonical,
    ));
    let mut full = incremental.clone();
    let initial_port = incremental.port_geometry(port).unwrap();
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(start);
    for (width, kept) in [(80.125, true), (90.0, false)] {
        store
            .resize_node(start, NodeSizing::fixed_size(CanvasSize::new(width, 40.0)))
            .unwrap();
        full.sync_graph(&store);
        incremental.sync_delta(&store, &delta);
        assert_eq!(full.port_geometry(port), kept.then_some(initial_port));
        assert_eq!(incremental.port_geometry(port), full.port_geometry(port));
        full.refresh_routes(&store);
        incremental.refresh_routes(&store);
        assert_eq!(
            incremental.edge_route(edge).unwrap().endpoints,
            full.edge_route(edge).unwrap().endpoints
        );
    }
}

#[test]
fn incremental_geometry_does_not_revisit_unrelated_selection() {
    let mut graph: Graph = Graph::new();
    let start = graph.add_node(card(1, 100.0, 100.0));
    let end = graph.add_node(card(2, 550.0, 100.0));
    let edge = graph.add_edge(Edge::between_nodes(start, end).with_id(EdgeId::from_u64(1)));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let unsynced_node = NodeId::from_u64(999);
    let unsynced_edge = EdgeId::from_u64(999);
    view.selection.nodes.extend([start, unsynced_node]);
    view.selection.edges.extend([edge, unsynced_edge]);
    let selection = view.selection.clone();
    graph.nodes.get_mut(&start).unwrap().pos.x += 12.0;
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(start);
    view.sync_delta(&graph, &delta);
    assert_eq!(view.selection, selection);

    graph.edges.get_mut(&edge).unwrap().hidden = true;
    delta.dirty_nodes.clear();
    delta.dirty_edges.push(edge);
    view.sync_delta(&graph, &delta);
    assert_eq!(view.selection.nodes, selection.nodes);
    assert_eq!(
        view.selection.edges.into_iter().collect::<Vec<_>>(),
        [unsynced_edge]
    );
}

#[test]
fn delta_document_switch_clears_view_state_even_when_ids_and_revisions_match() {
    let node = NodeId::from_u64(1);
    let mut original: Graph = Graph::with_id(GraphId::from_u64(10));
    original.add_node(card(1, 100.0, 100.0).with_sizing(NodeSizing::auto()));
    let mut replacement: Graph = Graph::with_id(GraphId::from_u64(11));
    replacement.add_node(card(1, 220.0, 100.0).with_sizing(NodeSizing::auto()));
    let original = GraphStore::new(original);
    let replacement = GraphStore::new(replacement);
    assert_eq!(original.revisions(), replacement.revisions());

    let mut view = CanvasView::new();
    view.sync_graph(&original);
    view.selection.select_node(node, SelectionMode::Replace);
    assert!(view.set_view_collapsed(&original, node, Some(true)));
    assert!(view.set_focus_root(&original, Some(node)));
    let measured = CanvasRect::new(CanvasPoint::new(100.0, 100.0), CanvasSize::new(42.0, 32.0));
    assert!(view.set_node_geometry(&original, node, measured, None, MeasurementKind::Canonical));
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(node);
    view.sync_delta(&replacement, &delta);

    let mut fresh = CanvasView::new();
    fresh.sync_graph(&replacement);
    assert_eq!(view.save_state(), fresh.save_state());
    assert_eq!(
        view.node_rect(&replacement, node),
        fresh.node_rect(&replacement, node)
    );
    assert_eq!(view.node_size(node), None);
}

struct ObservedSource<'a, S> {
    source: &'a S,
    topology_reads: Cell<usize>,
}

impl<'a, S> ObservedSource<'a, S> {
    fn new(source: &'a S) -> Self {
        Self {
            source,
            topology_reads: Cell::new(0),
        }
    }

    fn count_read(&self) {
        self.topology_reads.set(self.topology_reads.get() + 1);
    }
}

impl<S: GraphSource> GraphSource for ObservedSource<'_, S> {
    fn source_id(&self) -> GraphId {
        self.source.source_id()
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        self.source.revisions()
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.count_read();
        self.source.node(id)
    }

    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.count_read();
        self.source.for_each_node(f);
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.count_read();
        self.source.edge(id)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.count_read();
        self.source.for_each_edge(f);
    }
}

#[test]
fn empty_delta_for_synced_versionless_source_reads_no_topology() {
    let mut graph: Graph = Graph::with_id(GraphId::from_u64(41));
    let node = graph.add_node(card(1, 100.0, 100.0));
    let source = ObservedSource::new(&graph);
    let mut view = CanvasView::new();
    let delta = GraphDelta::default();
    view.sync_delta(&source, &delta);
    assert!(source.topology_reads.get() > 0);
    assert!(view.is_node_effectively_visible(node));
    source.topology_reads.set(0);
    view.sync_delta(&source, &delta);
    assert_eq!(source.topology_reads.get(), 0);
    assert!(view.is_node_effectively_visible(node));

    let different = Graph::<(), (), ()>::with_id(GraphId::from_u64(42));
    let different_source = ObservedSource::new(&different);
    view.sync_delta(&different_source, &delta);
    assert!(different_source.topology_reads.get() > 0);
    assert!(!view.is_node_effectively_visible(node));
}

#[test]
fn deleting_cycles_clears_both_parent_axes_on_the_survivor() {
    let mut graph: Graph = Graph::new();
    let first = NodeId::from_u64(1);
    let second = NodeId::from_u64(2);
    graph.add_node(
        card(1, 100.0, 100.0)
            .with_is_container(true)
            .with_branch_parent(second, 0)
            .with_container(second),
    );
    graph.add_node(
        card(2, 200.0, 100.0)
            .with_is_container(true)
            .with_branch_parent(first, 0)
            .with_container(first),
    );
    let survivor = graph.add_node(
        card(3, 300.0, 100.0)
            .with_branch_parent(first, 0)
            .with_container(second),
    );
    assert!(graph.validate().is_err());
    let mut store = GraphStore::new(graph);
    assert_eq!(
        store.delete([first, second], []).removed_nodes,
        [first, second]
    );
    let node = store.node(survivor).unwrap();
    assert_eq!((node.branch_parent, node.container), (None, None));
    assert!(store.graph().validate().is_ok());
    assert!(store.undo());
    let node = store.node(survivor).unwrap();
    assert_eq!(
        (node.branch_parent, node.container),
        (Some(first), Some(second))
    );
    assert!(store.redo());
    let node = store.node(survivor).unwrap();
    assert_eq!((node.branch_parent, node.container), (None, None));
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
    let source = ObservedSource::new(&graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&source);
    assert_eq!(engine.view.ancestors(a), [c, b]);
    assert_eq!(engine.view.descendants(a), [b, c]);
    assert_eq!(engine.view.container_children(a), [b]);
    assert_eq!(engine.view.container_children(b), [a]);
    assert_eq!(engine.view.build_outline_projection()[0].node, root);
    assert!(engine.view.set_focus_root(&source, Some(a)));
    let outline = engine.view.build_outline_projection();
    let rows: Vec<_> = outline
        .iter()
        .map(|row| (row.node, row.depth, row.parent))
        .collect();
    assert_eq!(rows, [(a, 0, None), (b, 1, Some(a)), (c, 2, Some(b))]);

    let policy = GraphPolicy::default();
    let start = ViewPoint::new(140.0, 120.0);
    let end = ViewPoint::new(290.0, 120.0);
    engine.session.on_node_drag_down(
        &source,
        &mut engine.view,
        a,
        start,
        ModifiersState::default(),
        &policy,
    );
    engine
        .session
        .on_pointer_move(&source, &mut engine.view, end, VIEWPORT, &policy, None);
    let presentation = engine.session.presentation(&source, &engine.view);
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
    let effects = engine.session.on_pointer_up(
        &source,
        &mut engine.view,
        Some(PointerButton::Left),
        end,
        &policy,
        None,
    );
    assert!(matches!(effects.changes(), [GraphChange::MoveNodes(moves)] if moves.len() == 3));
    assert_eq!(effects.capture, PointerCaptureEffect::Release);
    assert!(!engine.session.needs_tick());
}

#[test]
fn five_thousand_nodes_combine_typing_subtree_drag_minimap_and_animation() {
    const COLUMNS: u64 = 50;
    const ROWS: u64 = 100;
    let mut graph: Graph<String> = Graph::with_id(GraphId::from_u64(5000));
    for column in 0..COLUMNS {
        let base = column * ROWS + 1;
        let x = column as f32 * 260.0 + 80.0;
        let root = graph.add_node(
            Node::new("root", CanvasPoint::new(x, 120.0), String::new())
                .with_id(NodeId::from_u64(base))
                .with_fixed_size(CanvasSize::new(80.0, 40.0)),
        );
        for row in 1..ROWS {
            let child = graph.add_node(
                Node::new(
                    "card",
                    CanvasPoint::new(x + 110.0, 120.0 + (row - 1) as f32 * 64.0),
                    String::new(),
                )
                .with_id(NodeId::from_u64(base + row))
                .with_fixed_size(CanvasSize::new(80.0, 40.0))
                .with_branch_parent(root, row as i64),
            );
            graph.add_edge(
                Edge::between_nodes(root, child)
                    .with_id(EdgeId::from_u64(base + row))
                    .with_kind(EdgeKind::Structural)
                    .with_route(EdgeRoute::mindmap_branch()),
            );
        }
    }
    let mut store = GraphStore::new(graph);
    let root = NodeId::from_u64(1);
    let next_root = NodeId::from_u64(101);
    assert_eq!(store.graph().nodes.len(), 5_000);
    assert_eq!(store.graph().edges.len(), 4_950);
    let mut config = InteractionConfig::default();
    config.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(config);

    let observed = ObservedSource::new(&store);
    engine.sync(&observed);
    assert!(observed.topology_reads.get() > 0);
    let revisions = store.revisions();
    for _ in 0..200 {
        store
            .update_node_data_coalesced(root, "typing", |text| text.push('x'))
            .unwrap();
        let observed = ObservedSource::new(&store);
        engine.sync(&observed);
        assert_eq!(observed.topology_reads.get(), 0);
    }
    assert_eq!(store.revisions().spatial_key(), revisions.spatial_key());
    assert!(store.revisions().content > revisions.content);

    let gap = ViewPoint::new(490.0, 172.0);
    start_drag(&mut engine, &store, root, ViewPoint::new(120.0, 140.0));
    for y in [165.0, 174.0, 168.0, gap.y] {
        drag_move(&mut engine, &store, ViewPoint::new(gap.x, y));
        assert!(
            matches!(engine.session.drop_preview(&store, &engine.view).unwrap().intent,
            DropIntent::InsertSibling { parent: Some(parent), .. } if parent == next_root)
        );
    }
    let options = RenderLayoutOptions::default().with_viewport_size(VIEWPORT);
    let (presentation, layout) = engine.plan_frame(&store, &store.policy(), options);
    assert_eq!(presentation.dragging_nodes.len(), ROWS as usize);
    assert!(layout.foreground_nodes.iter().any(|item| item.id == root));
    assert!(layout.foreground_nodes.len() < 100);

    let world =
        MiniMapProjection::world_bounds(&store, &engine.view, &presentation, VIEWPORT).unwrap();
    let panel = ViewRect::new(ViewPoint::new(800.0, 600.0), ViewSize::new(180.0, 160.0));
    let projection = MiniMapProjection::build(world, panel, 6.0).unwrap();
    let mut minimap_options = MiniMapOptions::default();
    minimap_options.max_edges = Some(64);
    let minimap = build_minimap_scene(
        &store,
        &engine.view,
        &presentation,
        VIEWPORT,
        projection,
        minimap_options,
    );
    assert_eq!(minimap.nodes.len(), 5_000);
    assert_eq!(minimap.edges.len(), 64);
    let live_rect = engine
        .view
        .node_rect(&store, root)
        .unwrap()
        .translated(presentation.drag_delta)
        .unwrap();
    assert_eq!(
        minimap
            .nodes
            .iter()
            .find(|item| item.node == root)
            .unwrap()
            .rect,
        projection.canvas_rect_to_minimap(live_rect)
    );

    let before = engine.capture_layout_snapshot(&store);
    let effects = release(&mut engine, &store, gap);
    assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
    assert_eq!(store.node(root).unwrap().branch_parent, Some(next_root));
    assert_eq!(
        &engine.view.branch_children(Some(next_root))[..3],
        [NodeId::from_u64(102), root, NodeId::from_u64(103)]
    );
    assert!(engine.animate_layout_from(&before, &store));
    let target = ViewportTransform::new(CanvasPoint::new(-140.0, -25.0), 0.8).unwrap();
    assert!(
        engine
            .session
            .animate_viewport_to(&mut engine.view, target, ViewportTransition::FAST)
            .needs_tick
    );
    assert!(engine.session.viewport_animator().is_active());
    assert!(engine.session.layout_animator().is_active());
    for _ in 0..120 {
        if !engine.session.needs_tick() {
            break;
        }
        engine.session.on_tick(
            &store,
            &mut engine.view,
            1.0 / 60.0,
            VIEWPORT,
            &store.policy(),
            None,
        );
    }
    assert_eq!(engine.view.viewport, target);
    assert!(
        engine
            .session
            .presentation(&store, &engine.view)
            .node_visual_overrides
            .is_empty()
    );
    assert!(!engine.session.needs_tick());
    let idle = engine.session.on_tick(
        &store,
        &mut engine.view,
        1.0 / 60.0,
        VIEWPORT,
        &store.policy(),
        None,
    );
    assert!(!idle.needs_tick && !idle.needs_redraw);
}

#[test]
fn seeded_gestures_and_graph_deltas_keep_session_and_store_consistent() {
    #[derive(Clone, Copy)]
    enum Step {
        Tool(ToolMode),
        ExternalDrop(bool),
        ResizeEscape,
        StaleDrop,
        Move,
        Reparent,
        AddDelete,
    }

    let mut graph: Graph = Graph::with_id(GraphId::from_u64(2));
    let a = graph.add_node(card(20, 150.0, 140.0).with_resizable(true));
    let b = graph.add_node(card(21, 480.0, 140.0));
    let child = graph.add_node(card(22, 330.0, 360.0).with_branch_parent(a, 0));
    graph.add_edge(
        Edge::between_nodes(child, b)
            .with_kind(EdgeKind::Reference)
            .with_id(EdgeId::from_u64(1)),
    );
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    let policy = store.policy();
    let mut config = InteractionConfig::default();
    config.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(config);
    engine.sync(&store);
    let mut steps = [
        Step::Tool(ToolMode::Select),
        Step::Tool(ToolMode::Hand),
        Step::Tool(ToolMode::Connect),
        Step::Tool(ToolMode::Lasso),
        Step::Tool(ToolMode::Passthrough),
        Step::ExternalDrop(true),
        Step::ExternalDrop(false),
        Step::ResizeEscape,
        Step::StaleDrop,
        Step::Move,
        Step::Reparent,
        Step::AddDelete,
    ];
    let mut seed = 0x3cc2_4daf_1b28_2973_u64;
    for round in 0..8 {
        for index in (1..steps.len()).rev() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            steps.swap(index, (seed >> 32) as usize % (index + 1));
        }
        let jitter = ((seed >> 32) % 10) as f32 + 6.0;
        for step in steps {
            let rect = engine.view.node_rect(&store, a).unwrap();
            let viewport = engine.view.viewport;
            let start = viewport
                .screen_point_for_canvas(rect.center().unwrap())
                .unwrap();
            let target = viewport
                .screen_point_for_canvas(CanvasPoint::new(520.0, 160.0))
                .unwrap();
            let shifted = ViewPoint::new(start.x, start.y + 90.0 + jitter);
            let mut delta = GraphDelta::default();
            let before = engine.view.save_state();
            engine.session.set_tool_mode(ToolMode::Select);
            match step {
                Step::Tool(mode) => {
                    engine.session.set_tool_mode(mode);
                    match mode {
                        ToolMode::Select => {
                            start_drag(&mut engine, &store, a, start);
                            drag_move(&mut engine, &store, shifted);
                            assert!(
                                engine
                                    .session
                                    .presentation(&store, &engine.view)
                                    .dragging_nodes
                                    .contains(&a)
                            );
                            let wrong_button = engine.session.on_pointer_up(
                                &store,
                                &mut engine.view,
                                Some(PointerButton::Right),
                                shifted,
                                &policy,
                                None,
                            );
                            assert!(wrong_button.batch.is_empty());
                            assert_eq!(engine.session.captured_button(), Some(PointerButton::Left));
                            let escape = engine.session.on_key_action(
                                &store,
                                &mut engine.view,
                                CanvasKeyAction::Escape,
                                &policy,
                            );
                            assert_eq!(escape.capture, PointerCaptureEffect::Release);
                            assert!(
                                escape.batch.is_empty()
                                    && release(&mut engine, &store, shifted).batch.is_empty()
                            );
                        }
                        ToolMode::Hand => {
                            start_drag(&mut engine, &store, a, start);
                            let end = ViewPoint::new(start.x + jitter, start.y - jitter);
                            drag_move(&mut engine, &store, end);
                            assert!(release(&mut engine, &store, end).batch.is_empty());
                            assert_ne!(engine.view.viewport, viewport);
                            assert_eq!(engine.view.node_rect(&store, a), Some(rect));
                        }
                        ToolMode::Connect => {
                            start_drag(&mut engine, &store, a, start);
                            drag_move(&mut engine, &store, target);
                            let wire = engine
                                .session
                                .presentation(&store, &engine.view)
                                .connection_preview
                                .unwrap();
                            assert_eq!(
                                (wire.from_node, wire.target_node, wire.valid),
                                (a, Some(b), Some(true))
                            );
                            let effects = release(&mut engine, &store, target);
                            assert!(
                                matches!(effects.changes(), [GraphChange::Connect { source, target, .. }] if *source == a && *target == b)
                            );
                            assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
                            assert!(store.undo());
                            engine.sync(&store);
                        }
                        ToolMode::Lasso => {
                            let corner = ViewPoint::new(start.x - 55.0, start.y - 35.0);
                            engine.session.on_canvas_pointer_down(
                                &store,
                                &mut engine.view,
                                PointerButton::Left,
                                corner,
                                ModifiersState::default(),
                                &policy,
                            );
                            for (x, y) in
                                [(55.0, -35.0), (55.0, 35.0), (-55.0, 35.0), (-55.0, -35.0)]
                            {
                                drag_move(
                                    &mut engine,
                                    &store,
                                    ViewPoint::new(start.x + x, start.y + y),
                                );
                            }
                            assert!(
                                engine
                                    .session
                                    .presentation(&store, &engine.view)
                                    .lasso_polygon
                                    .len()
                                    >= 4
                            );
                            assert!(release(&mut engine, &store, corner).batch.is_empty());
                            assert!(engine.view.selection.nodes.contains(&a));
                        }
                        ToolMode::Cut => {
                            let down = engine.session.on_canvas_pointer_down(
                                &store,
                                &mut engine.view,
                                PointerButton::Left,
                                start,
                                ModifiersState::default(),
                                &policy,
                            );
                            assert_eq!(
                                down.capture,
                                PointerCaptureEffect::Capture(PointerButton::Left)
                            );
                            drag_move(&mut engine, &store, shifted);
                            assert!(
                                !engine
                                    .session
                                    .presentation(&store, &engine.view)
                                    .cut_polyline
                                    .is_empty()
                            );
                            let _ = release(&mut engine, &store, shifted);
                        }
                        ToolMode::Passthrough => {
                            let ignored = engine.session.on_node_drag_down(
                                &store,
                                &mut engine.view,
                                a,
                                start,
                                ModifiersState::default(),
                                &policy,
                            );
                            assert_eq!(ignored.capture, PointerCaptureEffect::NoChange);
                            assert!(release(&mut engine, &store, shifted).batch.is_empty());
                            assert_eq!(engine.view.save_state(), before);
                        }
                        _ => {}
                    }
                }
                Step::ExternalDrop(commit) => {
                    let payload = format!("excerpt-{round}");
                    engine.session.on_external_drag_enter(
                        &store,
                        &engine.view,
                        target,
                        Some(payload.clone()),
                    );
                    let motion = engine.session.on_external_drag_move(
                        &store,
                        &engine.view,
                        ViewPoint::new(2.0, 400.0),
                        VIEWPORT,
                    );
                    assert!(motion.needs_tick);
                    let result = if commit {
                        engine
                            .session
                            .on_external_drag_drop(&store, &engine.view, start)
                    } else {
                        engine.session.on_external_drag_cancel();
                        engine
                            .session
                            .on_external_drag_drop(&store, &engine.view, start)
                    };
                    assert!(result.batch.is_empty());
                    if commit {
                        assert!(
                            matches!(result.events.as_slice(), [CanvasEvent::DropCommitted { preview, dragged_nodes, external_payload_id: Some(id) }]
                            if preview.intent == (DropIntent::MergeInto { target: a }) && dragged_nodes.is_empty() && id == &payload)
                        );
                    } else {
                        assert!(result.events.is_empty());
                    }
                }
                Step::ResizeEscape => {
                    let handle = viewport
                        .screen_point_for_canvas(CanvasPoint::new(rect.right(), rect.top() + 20.0))
                        .unwrap();
                    let end = ViewPoint::new(handle.x + jitter + 80.0, handle.y);
                    let down = engine.session.on_resize_handle_down(
                        &store,
                        &mut engine.view,
                        a,
                        ResizeHandle::Right,
                        handle,
                        &policy,
                    );
                    assert_eq!(
                        down.capture,
                        PointerCaptureEffect::Capture(PointerButton::Left)
                    );
                    drag_move(&mut engine, &store, end);
                    assert!(
                        engine
                            .session
                            .presentation(&store, &engine.view)
                            .resizing_node
                            .is_some()
                    );
                    let cancel = engine.session.on_key_action(
                        &store,
                        &mut engine.view,
                        CanvasKeyAction::Escape,
                        &policy,
                    );
                    assert_eq!(cancel.capture, PointerCaptureEffect::Release);
                    assert!(
                        cancel.batch.is_empty()
                            && release(&mut engine, &store, end).batch.is_empty()
                    );
                    assert_eq!(engine.view.node_rect(&store, a), Some(rect));
                }
                Step::StaleDrop => {
                    let topology = store.revisions().topology;
                    let original = store.node(a).unwrap().pos;
                    start_drag(&mut engine, &store, a, start);
                    drag_move(&mut engine, &store, shifted);
                    let collapsed = store.node(b).unwrap().collapsed;
                    store.set_collapsed(b, !collapsed).unwrap();
                    engine.sync(&store);
                    let committed = release(&mut engine, &store, shifted);
                    assert_eq!(committed.batch.base_topology_rev, Some(topology));
                    let report = engine.apply_effects(&mut store, &committed).unwrap();
                    assert!(
                        !report.applied
                            && report.error.unwrap().starts_with("stale topology revision")
                    );
                    assert_eq!(store.node(a).unwrap().pos, original);
                    assert_eq!(store.node(b).unwrap().collapsed, !collapsed);
                }
                Step::Move => {
                    store
                        .move_nodes([(a, CanvasPoint::new(150.0 + jitter, 140.0))])
                        .unwrap();
                    delta.dirty_nodes.push(a);
                    assert_delta_parity(&mut engine.view, &store, before, &delta);
                }
                Step::Reparent => {
                    let parent = if store.node(child).unwrap().branch_parent == Some(a) {
                        b
                    } else {
                        a
                    };
                    store.reparent_branch(child, Some(parent), 0, None).unwrap();
                    delta.dirty_nodes.push(child);
                    delta.hierarchy_changed = round % 2 == 0;
                    assert_delta_parity(&mut engine.view, &store, before, &delta);
                }
                Step::AddDelete => {
                    let temporary = store
                        .add_node(card(1 + round, rect.left(), rect.top()))
                        .unwrap();
                    delta.dirty_nodes.push(temporary);
                    assert_delta_parity(&mut engine.view, &store, before, &delta);
                    assert_eq!(engine.view.draw_order.last(), Some(&temporary));
                    assert_eq!(engine.view.pick_node(&store, start), Some(temporary));
                    engine
                        .view
                        .selection
                        .select_node(temporary, SelectionMode::Add);
                    let before_delete = engine.view.save_state();
                    store.delete([temporary], []);
                    delta.dirty_nodes.clear();
                    delta.removed_nodes.push(temporary);
                    assert_delta_parity(&mut engine.view, &store, before_delete, &delta);
                    assert!(!engine.view.selection.nodes.contains(&temporary));
                }
            }
            let idle = engine.session.presentation(&store, &engine.view);
            assert!(
                idle.drop_preview.is_none()
                    && idle.resizing_node.is_none()
                    && idle.connection_preview.is_none()
            );
            assert!(idle.dragging_nodes.is_empty() && idle.lasso_polygon.is_empty());
            assert!(engine.session.captured_button().is_none() && !engine.session.needs_tick());
            assert!(engine.view.viewport.is_valid());
        }
    }
}

fn json_roundtrip<T: Serialize + DeserializeOwned>(value: &T) -> T {
    serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
}

#[test]
fn serde_roundtrips_v1_geometry_and_graph_changes() {
    let a = NodeId::from_u64(1);
    let b = NodeId::from_u64(2);
    let edge = EdgeId::from_u64(3);
    let pos = CanvasPoint::new(-40.0, 32.0);
    let rect = CanvasRect::new(pos, CanvasSize::new(240.0, 160.0));
    let sizing = NodeSizing {
        width: AxisSize::fixed(170.0),
        height: AxisSize::range(Some(30.0), Some(160.0)),
    };
    let extents = [
        NodeExtent::Unbounded,
        NodeExtent::Container,
        NodeExtent::Rect(rect),
    ];
    let sizes = [NodeSizing::auto(), sizing, NodeSizing::fixed_height(60.0)];
    let anchors = [
        EdgeAnchor::port(PortId::from_u64(4)),
        EdgeAnchor::side_at(HandlePosition::Bottom, 0.25),
        EdgeAnchor::floating(FloatingStrategy::NearestSide),
        EdgeAnchor::floating(FloatingStrategy::RectIntersection),
        EdgeAnchor::floating(FloatingStrategy::HorizontalAuto),
        EdgeAnchor::floating(FloatingStrategy::VerticalAuto),
    ];
    assert_eq!(json_roundtrip(&extents), extents);
    assert_eq!(json_roundtrip(&sizes), sizes);
    assert_eq!(json_roundtrip(&anchors), anchors);
    let changes = vec![
        GraphChange::MoveNodes(vec![(a, pos)]),
        GraphChange::ResizeNode { node: a, sizing },
        GraphChange::ReparentBranch {
            node: a,
            parent: Some(b),
            sibling_order: i64::MIN,
            side: Some(BranchSide::Left),
        },
        GraphChange::ReorderSiblings {
            parent: None,
            ordered_nodes: vec![a, b],
        },
        GraphChange::SetContainer {
            node: a,
            container: Some(b),
        },
        GraphChange::SetContainer {
            node: a,
            container: None,
        },
        GraphChange::SetCollapsed {
            node: b,
            collapsed: true,
        },
        GraphChange::Connect {
            source: a,
            source_anchor: anchors[0],
            target: b,
            target_anchor: anchors[1],
            kind: EdgeKind::Reference,
        },
        GraphChange::Reconnect {
            edge,
            endpoint: EdgeEndpoint::Target,
            node: a,
            anchor: anchors[4],
        },
        GraphChange::Disconnect(edge),
        GraphChange::SetEdgeRoute {
            edge,
            route: EdgeRoute::Polyline,
            waypoints: Some(vec![pos]),
        },
        GraphChange::Delete {
            nodes: vec![a],
            edges: vec![edge],
        },
    ];
    assert_eq!(json_roundtrip(&changes), changes);
    let batch = ChangeBatch::new(changes, Some(u64::MAX));
    assert_eq!(json_roundtrip(&batch), batch);
}

fn assert_painted_proxies(
    engine: &mut CanvasEngine,
    store: &GraphStore,
    presentation: &InteractionPresentation,
    expected_anchor: CanvasPoint,
    dynamic: bool,
) {
    let plan = engine.plan_edges(store, VIEWPORT, presentation);
    let edges: Vec<_> = plan
        .resting_edges
        .iter()
        .chain(&plan.elevated_edges)
        .collect();
    assert_eq!(edges.len(), 2);
    for (id, endpoint) in [(1, EdgePathAnchor::Source), (2, EdgePathAnchor::Target)] {
        let item = edges
            .iter()
            .find(|item| item.edge == EdgeId::from_u64(id))
            .unwrap();
        assert!(item.proxied);
        assert_eq!(matches!(item.path, EdgePathRef::Dynamic(_)), dynamic);
        let path = item.path.path(&engine.view).unwrap();
        assert_eq!(path.sample(endpoint).unwrap().point, expected_anchor);
    }
}

#[test]
fn restored_folded_ancestor_keeps_proxy_edges_live_through_drag_resize_and_animation() {
    let mut graph: Graph = Graph::with_id(GraphId::from_u64(3));
    let focus = graph.add_node(card(1, 100.0, 600.0).with_collapsed(true));
    let folded = graph.add_node(
        card(2, 1200.0, 100.0)
            .with_branch_parent(focus, 0)
            .with_sizing(NodeSizing::fixed_height(40.0))
            .with_resizable(true),
    );
    let first_hidden = graph.add_node(card(3, 1460.0, 100.0).with_branch_parent(folded, 0));
    let second_hidden = graph.add_node(card(4, 1460.0, 180.0).with_branch_parent(folded, 1));
    let peer = graph.add_node(card(5, 1700.0, 100.0).with_branch_parent(focus, 1));
    let outside = graph.add_node(card(6, 1900.0, 220.0));
    graph.add_edge(
        Edge::between_nodes(first_hidden, peer)
            .with_id(EdgeId::from_u64(1))
            .with_kind(EdgeKind::Reference),
    );
    graph.add_edge(
        Edge::between_nodes(peer, second_hidden)
            .with_id(EdgeId::from_u64(2))
            .with_kind(EdgeKind::Reference),
    );
    let policy = GraphPolicy::default().with_resizable(true);
    let mut store = GraphStore::new(json_roundtrip(&graph)).with_policy(policy);
    let mut initial = CanvasView::new();
    initial.sync_graph(&store);
    assert!(initial.set_view_collapsed(&store, focus, Some(false)));
    assert!(initial.set_view_collapsed(&store, folded, Some(true)));
    assert!(initial.set_focus_root(&store, Some(focus)));
    initial
        .selection
        .select_node(folded, SelectionMode::Replace);
    initial
        .selection
        .select_edge(EdgeId::from_u64(2), SelectionMode::Add);
    assert!(initial.bring_to_front(folded));
    let state = json_roundtrip(&initial.save_state());
    assert_eq!(state, initial.save_state());
    assert_eq!(state.fold_overrides.get(&focus), Some(&false));
    assert_eq!(state.fold_overrides.get(&folded), Some(&true));
    assert_eq!(state.focus_root, Some(focus));

    let mut config = InteractionConfig::default();
    config.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(config);
    engine.sync(&store);
    engine.view.restore_state(state.clone(), &store);
    assert_eq!(engine.view.save_state(), state);
    assert!(!engine.view.is_node_effectively_visible(outside));
    assert_eq!(
        engine.view.visible_endpoint_or_proxy(first_hidden),
        Some(folded)
    );
    assert_eq!(engine.view.collapsed_descendant_count(folded), 2);

    let options = RenderLayoutOptions::default().with_viewport_size(VIEWPORT);
    let (idle, _) = engine.plan_frame(&store, &policy, options);
    let culled = engine.plan_edges(&store, VIEWPORT, &idle);
    assert!(culled.resting_edges.is_empty() && culled.elevated_edges.is_empty());
    let panned = ViewportTransform::new(CanvasPoint::new(-1100.0, 0.0), 1.0).unwrap();
    engine.session.set_viewport(&mut engine.view, panned);
    start_drag(&mut engine, &store, folded, ViewPoint::new(140.0, 120.0));
    engine
        .session
        .set_viewport(&mut engine.view, ViewportTransform::default());
    let destination = ViewPoint::new(440.0, 120.0);
    drag_move(&mut engine, &store, destination);
    let (drag, layout) = engine.plan_frame(&store, &policy, options);
    assert!(drag.dragging_nodes.contains(&first_hidden));
    assert!(
        layout
            .foreground_nodes
            .iter()
            .any(|item| item.id == folded && item.accepts_canonical_measurement())
    );
    let measured = CanvasRect::new(CanvasPoint::new(400.0, 100.0), CanvasSize::new(140.0, 40.0));
    assert!(engine.view.set_node_geometry(
        &store,
        folded,
        measured,
        None,
        MeasurementKind::Canonical
    ));
    assert_painted_proxies(
        &mut engine,
        &store,
        &drag,
        CanvasPoint::new(540.0, 120.0),
        true,
    );
    let mut effects = release(&mut engine, &store, destination);
    effects.batch = json_roundtrip(&effects.batch);
    assert!(engine.apply_effects(&mut store, &effects).unwrap().applied);
    assert_eq!(store.node(first_hidden).unwrap().pos.x, 660.0);
    let (idle, _) = engine.plan_frame(&store, &policy, options);
    assert_painted_proxies(
        &mut engine,
        &store,
        &idle,
        CanvasPoint::new(540.0, 120.0),
        false,
    );

    store
        .move_nodes([(folded, CanvasPoint::new(1200.0, 100.0))])
        .unwrap();
    engine.sync(&store);
    engine.session.set_viewport(&mut engine.view, panned);
    let down = engine.session.on_resize_handle_down(
        &store,
        &mut engine.view,
        folded,
        ResizeHandle::Right,
        ViewPoint::new(240.0, 120.0),
        &policy,
    );
    assert_eq!(
        down.capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
    engine
        .session
        .set_viewport(&mut engine.view, ViewportTransform::default());
    drag_move(&mut engine, &store, ViewPoint::new(1420.0, 120.0));
    let (resize, layout) = engine.plan_frame(
        &store,
        &policy,
        options.with_viewport_size(ViewSize::new(1600.0, 800.0)),
    );
    let preview_rect = resize.resizing_node.unwrap().rect;
    let item = layout
        .foreground_nodes
        .iter()
        .find(|item| item.id == folded)
        .unwrap();
    assert_eq!(item.lod, NodeLod::Full);
    assert!(item.resizing);
    let measurement_kind = if item.accepts_canonical_measurement() {
        MeasurementKind::Canonical
    } else {
        MeasurementKind::PresentationOnly
    };
    assert!(
        !engine
            .view
            .set_node_geometry(&store, folded, preview_rect, None, measurement_kind)
    );
    assert_painted_proxies(
        &mut engine,
        &store,
        &resize,
        CanvasPoint::new(1420.0, 120.0),
        true,
    );
    engine
        .session
        .on_key_action(&store, &mut engine.view, CanvasKeyAction::Escape, &policy);
    assert_eq!(
        engine.view.node_rect(&store, folded).unwrap().size.width,
        140.0
    );
    assert!(!engine.session.needs_tick());

    store
        .move_nodes([(folded, CanvasPoint::new(700.0, 100.0))])
        .unwrap();
    let before = engine.capture_layout_snapshot(&store);
    store
        .move_nodes([(folded, CanvasPoint::new(1350.0, 100.0))])
        .unwrap();
    assert!(engine.animate_layout_from(&before, &store));
    let mut prev_x = 700.0;
    for _ in 0..60 {
        if !engine.session.needs_tick() {
            break;
        }
        let (motion, _) = engine.plan_frame(&store, &policy, options);
        let x = motion.node_visual_overrides[&folded].x;
        assert!((prev_x..1350.0).contains(&x));
        assert_painted_proxies(
            &mut engine,
            &store,
            &motion,
            CanvasPoint::new(x + 140.0, 120.0),
            true,
        );
        prev_x = x;
        engine.session.on_tick(
            &store,
            &mut engine.view,
            1.0 / 60.0,
            VIEWPORT,
            &policy,
            None,
        );
    }
    assert!(prev_x > 700.0);
    assert!(!engine.session.needs_tick());
    let (idle, _) = engine.plan_frame(&store, &policy, options);
    let culled = engine.plan_edges(&store, VIEWPORT, &idle);
    assert!(culled.resting_edges.is_empty() && culled.elevated_edges.is_empty());
    engine.session.set_viewport(&mut engine.view, panned);
    let (idle, _) = engine.plan_frame(&store, &policy, options);
    assert_painted_proxies(
        &mut engine,
        &store,
        &idle,
        CanvasPoint::new(1490.0, 120.0),
        false,
    );
}

#[test]
fn container_size_animation_protects_canonical_measurements_and_settles_without_idle_ticks() {
    let mut graph = Graph::<(), (), ()>::new();
    let mut frame = Node::new("frame", CanvasPoint::new(40.0, 40.0), ())
        .with_fixed_size(CanvasSize::new(300.0, 200.0))
        .with_z_index(-1);
    frame.is_container = true;
    let fid = graph.add_node(frame);
    let mut store = GraphStore::new(graph);

    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    engine.session.layout_animator_mut().duration_secs = 0.20;

    let before = engine.capture_layout_rect_snapshot(&store);
    assert!(
        store
            .apply_change_batch(&ChangeBatch::new(
                vec![
                    GraphChange::MoveNodes(vec![(fid, CanvasPoint::new(80.0, 60.0))]),
                    GraphChange::ResizeNode {
                        node: fid,
                        sizing: NodeSizing::fixed(500.0, 320.0),
                    },
                ],
                None,
            ))
            .applied
    );
    engine.sync(&store);
    assert!(engine.animate_layout_from_rect_snapshot(&before, &store));
    assert!(engine.session.needs_tick());

    // Halfway through animation: size smoothly interpolated and canonical measurement protected.
    let tick = engine.session.on_tick(
        &store,
        &mut engine.view,
        0.10,
        VIEWPORT,
        &store.policy(),
        None,
    );
    assert!(tick.needs_tick);
    let (pres, plan) = engine.plan_frame(
        &store,
        &store.policy(),
        RenderLayoutOptions::default().with_viewport_size(VIEWPORT),
    );
    let anim_size = pres
        .node_size_overrides
        .get(&fid)
        .copied()
        .expect("frame size override active mid-animation");
    assert!(anim_size.width > 300.0 && anim_size.width < 500.0);
    assert!(anim_size.height > 200.0 && anim_size.height < 320.0);
    let item = plan
        .backdrop_nodes
        .iter()
        .find(|n| n.id == fid)
        .expect("frame in backdrop_nodes");
    assert!(item.animating_size);
    assert!(
        !item.accepts_canonical_measurement(),
        "animating container must not overwrite canonical measurements"
    );

    // Completing animation settles cleanly with zero idle ticks.
    let done = engine.session.on_tick(
        &store,
        &mut engine.view,
        0.15,
        VIEWPORT,
        &store.policy(),
        None,
    );
    assert!(!done.needs_tick);
    assert!(!engine.session.needs_tick());
    let (_, settled_plan) = engine.plan_frame(
        &store,
        &store.policy(),
        RenderLayoutOptions::default().with_viewport_size(VIEWPORT),
    );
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
    graph.add_edge(Edge::between_nodes(root, child).with_kind(EdgeKind::Structural));
    let mut store = GraphStore::new(graph);

    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    engine.select_node(&store, Some(root));

    // Press F to fold -> child becomes hidden.
    let _ = engine.session.on_key_action(
        &store,
        &mut engine.view,
        CanvasKeyAction::ToggleCollapse,
        &store.policy(),
    );
    assert!(!engine.view.is_node_effectively_visible(child));

    // Press F again to unfold -> child reveals with spawn animation starting from parent anchor.
    let effects = engine.session.on_key_action(
        &store,
        &mut engine.view,
        CanvasKeyAction::ToggleCollapse,
        &store.policy(),
    );
    assert!(engine.view.is_node_effectively_visible(child));
    assert!(effects.needs_redraw);
    assert!(
        engine.session.needs_tick(),
        "keyboard F unfold must animate revealed descendants"
    );
    assert_eq!(
        engine
            .session
            .layout_animator()
            .visual_pos(child, CanvasPoint::new(340.0, 100.0)),
        CanvasPoint::new(80.0, 100.0)
    );

    // High-level CanvasEngine command helpers auto-sync and are atomic Undo steps.
    assert!(engine.set_nodes_muted(&mut store, vec![child], true));
    assert!(store.graph().nodes[&child].muted);
    assert!(engine.set_nodes_locked(&mut store, vec![child], true));
    assert_eq!(store.graph().nodes[&child].draggable, Some(false));
    assert!(engine.dissolve_node(&mut store, child));
    assert!(!store.graph().nodes.contains_key(&child));
    assert!(store.undo());
    assert!(store.graph().nodes.contains_key(&child));
}
