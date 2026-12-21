//! Integration coverage for v1 geometry, semantic gestures, and controlled graph sources.

use std::cell::Cell;

use jellyflow::{
    ApplyOutcome, AxisSize, BranchSide, CanvasEffects, CanvasEngine, CanvasEvent, CanvasInput,
    CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, CanvasView, ChangeBatch, ChangeReceipt,
    ChildDropZoneMode, CommitError, DragSubject, DropCommitOutcome, DropIntent, DropMergeMode,
    DropPolicy, DropPreview, Edge, EdgeAnchor, EdgeEndpoint, EdgeEndpointPosition, EdgeFacts,
    EdgeHitTestOptions, EdgeId, EdgeKind, EdgePathAnchor, EdgePathRef, EdgePosition, EdgeRoute,
    EmptyWireDropPolicy, ExternalDragInput, FloatingStrategy, FramePlan, Graph, GraphChange,
    GraphCommandTarget, GraphDelta, GraphId, GraphPolicy, GraphRevisions, GraphSource, GraphStore,
    HandlePosition, HitTarget, InputContext, InteractionPresentation, KeySample, LayoutAnimator,
    LayoutSnapshot, LogicalKey, MeasuredPort, MeasurementKind, MiniMapOptions, ModifiersState,
    Node, NodeExtent, NodeFacts, NodeId, NodeLod, NodeMeasurement, NodeSizing, PathCommand,
    PointerButton, PointerCaptureEffect, PointerSample, Port, PortCapacity, PortDirection, PortId,
    PortMeasurement, RenderLayoutOptions, ResizeHandle, Selection, SelectionMode, ToolMode,
    ViewPoint, ViewRect, ViewSize, ViewState, ViewportHistory, ViewportTransform,
    ViewportTransition, ZoomRange, build_minimap_scene, edge_path_distance, evaluate_drop_zone,
    resolve_edge_path, resolve_edge_path_ex,
};
use serde::{Serialize, de::DeserializeOwned};

#[path = "stateful_v1/styling.rs"]
mod styling;

#[path = "contracts/frame_input.rs"]
mod frame_input;

const VIEWPORT: ViewSize = ViewSize::new(1000.0, 800.0);

fn card(id: u64, x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(80.0, 40.0))
}

fn input_context() -> InputContext {
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    context
}

fn pointer_at(pos: ViewPoint, viewport: ViewSize) -> PointerSample {
    PointerSample::new(
        pos,
        PointerButton::Left,
        ModifiersState::default(),
        viewport,
        0.0,
        1,
    )
}

fn pointer(pos: ViewPoint) -> PointerSample {
    pointer_at(pos, VIEWPORT)
}

fn press(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    pos: ViewPoint,
) -> CanvasEffects {
    engine.dispatch(
        target,
        CanvasInput::PointerDown(pointer(pos)),
        input_context(),
    )
}

fn start_drag(engine: &mut CanvasEngine, target: &mut impl GraphCommandTarget, pos: ViewPoint) {
    assert_eq!(
        press(engine, target, pos).capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
}

fn drag_move(engine: &mut CanvasEngine, target: &mut impl GraphCommandTarget, pos: ViewPoint) {
    assert!(
        engine
            .dispatch(
                target,
                CanvasInput::PointerMove(pointer(pos)),
                input_context()
            )
            .redraw
    );
}

fn release(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    pos: ViewPoint,
) -> CanvasEffects {
    engine.dispatch(
        target,
        CanvasInput::PointerUp(pointer(pos)),
        input_context(),
    )
}

fn key(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    logical: LogicalKey,
    modifiers: ModifiersState,
) -> CanvasEffects {
    engine.dispatch(
        target,
        CanvasInput::Key(KeySample::new(logical, modifiers)),
        input_context(),
    )
}

fn tick(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    dt_secs: f32,
) -> CanvasEffects {
    engine.dispatch(target, CanvasInput::Tick { dt_secs }, input_context())
}

fn frame(
    engine: &mut CanvasEngine,
    source: &impl GraphSource,
    viewport_size: ViewSize,
) -> FramePlan {
    let mount = engine.begin_frame(source, viewport_size);
    engine.finish_frame(source, mount, [])
}

fn resize_handle_pos(
    engine: &mut CanvasEngine,
    source: &impl GraphSource,
    node: NodeId,
    handle: ResizeHandle,
) -> ViewPoint {
    let plan = frame(engine, source, VIEWPORT);
    let item = plan
        .resize_handles
        .iter()
        .find(|item| item.node == node && item.handle == handle)
        .expect("selected node has a resize handle");
    assert_eq!(
        plan.hit_plan.pick(engine.view(), source, item.screen_pos),
        HitTarget::Resize(node, handle)
    );
    item.screen_pos
}

fn select_nodes(
    engine: &mut CanvasEngine,
    source: &impl GraphSource,
    nodes: impl IntoIterator<Item = NodeId>,
) {
    let mut selection = Selection::default();
    selection.nodes.extend(nodes);
    engine.set_selection(source, selection);
}

fn applied(outcome: ApplyOutcome) -> ChangeReceipt {
    let ApplyOutcome::Applied(receipt) = outcome else {
        panic!("expected an applied command, got {outcome:?}");
    };
    receipt
}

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
fn mute_and_lock_are_atomic_undo_steps_and_reach_the_scene() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(1, 100.0, 100.0));
    let mut custom = card(2, 300.0, 100.0).with_resizable(true);
    custom.draggable = Some(true);
    let b = graph.add_node(custom);
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store: GraphStore = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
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
    let plan = engine.begin_frame(&store, VIEWPORT);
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
    let unlocked = engine.begin_frame(&store, VIEWPORT);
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
    let restored = engine.begin_frame(&store, VIEWPORT);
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
    let receipt = applied(store.apply_change_batch(&ChangeBatch::new(Vec::from(edits))));
    assert_eq!(receipt.delta.dirty_nodes, [a, b]);
    assert!(!store.node(a).unwrap().muted);
    assert_eq!(store.node(a).unwrap().draggable, Some(true));
    assert_eq!(store.node(a).unwrap().resizable, Some(true));
    assert!(store.undo());
    assert!(store.node(a).unwrap().muted && store.node(b).unwrap().muted);
    assert_eq!(store.node(a).unwrap().draggable, Some(false));
    assert_eq!(store.node(b).unwrap().resizable, Some(false));
    assert!(matches!(
        store.apply_change_batch(&ChangeBatch::new(vec![
            GraphChange::SetNodesMuted {
                nodes: vec![a, b],
                muted: false
            },
            GraphChange::SetNodesLocked {
                nodes: vec![missing],
                locked: false
            },
        ])),
        ApplyOutcome::Rejected(_)
    ));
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
    let mut store: GraphStore = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    select_nodes(&mut engine, &store, [a, b, offscreen]);
    let midpoint = ViewPoint::new(280.0, 120.0);
    drag_move(&mut engine, &mut store, midpoint);
    let idle = frame(&mut engine, &store, VIEWPORT);
    assert_eq!(
        idle.selection_screen_bounds,
        Some(ViewRect::new(
            ViewPoint::new(100.0, 100.0),
            ViewSize::new(360.0, 40.0),
        ))
    );
    assert_eq!(idle.hovered_edge_midpoint, Some((edge, midpoint)));
    assert!(idle.edge_labels.is_empty());

    start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
    drag_move(&mut engine, &mut store, ViewPoint::new(200.0, 120.0));
    let drag = frame(&mut engine, &store, VIEWPORT);
    assert!(drag.presentation.dragging_nodes.contains(&a));
    assert_eq!(drag.selection_screen_bounds, None);
    assert_eq!(drag.hovered_edge_midpoint, None);

    let mut presentation = drag.presentation;
    presentation.hovered_edge = Some(edge);
    let synthetic_hover = engine.view().clone().build_render_layout_plan(
        &store,
        &presentation,
        &store.policy(),
        RenderLayoutOptions::default().with_viewport_size(VIEWPORT),
    );
    assert_eq!(synthetic_hover.hovered_edge_midpoint, None);

    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());
    engine.dispatch(&mut store, CanvasInput::PointerLeave, input_context());
    engine.set_tool_mode(ToolMode::Hand);
    let down = press(&mut engine, &mut store, midpoint);
    assert!(down.redraw && !down.needs_tick);
    let pan = frame(&mut engine, &store, VIEWPORT);
    assert_eq!(pan.selection_screen_bounds, None);
    assert_eq!(pan.hovered_edge_midpoint, None);

    let up = release(&mut engine, &mut store, midpoint);
    assert!(up.redraw && !up.needs_tick);
    let stationary = frame(&mut engine, &store, VIEWPORT);
    assert_eq!(
        stationary.selection_screen_bounds,
        idle.selection_screen_bounds
    );
    assert!(engine.toggle_view_collapsed(&store, a));
    let mut view = engine.view().clone();
    let mut presentation = InteractionPresentation::default();
    presentation.hovered_edge = Some(proxy_edge);
    let proxy = view.build_render_layout_plan(
        &store,
        &presentation,
        &store.policy(),
        RenderLayoutOptions::default().with_viewport_size(VIEWPORT),
    );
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
    let mut store = GraphStore::<(), (), ()>::new(Graph::new());
    engine.sync(&store);
    let first = engine.viewport();
    let second = ViewportTransform::new(CanvasPoint::new(180.0, 120.0), 2.0).unwrap();
    assert!(!engine.navigate_to(first, None).redraw);
    assert!(!engine.can_navigate_back());
    assert!(
        engine
            .navigate_to(second, Some(ViewportTransition::FAST))
            .needs_tick
    );
    assert_eq!(engine.viewport(), first);
    assert_eq!(engine.viewport_destination(), second);
    let alt = ModifiersState::new(false, true, false, false, false);
    let back = key(&mut engine, &mut store, LogicalKey::ArrowLeft, alt);
    assert!(!back.needs_tick);
    assert_eq!(engine.viewport(), first);
    assert!(engine.can_navigate_forward());
    let forward = key(&mut engine, &mut store, LogicalKey::ArrowRight, alt);
    assert!(forward.needs_tick);
    let settled = tick(&mut engine, &mut store, 1.0);
    assert!(!settled.needs_tick);
    assert_eq!(engine.viewport(), second);
}

#[test]
fn bookmarks_round_trip_with_the_view_and_default_in_older_states() {
    let mut graph = Graph::<(), (), ()>::new();
    let root = graph.add_node(card(1, 20.0, 30.0));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.save_bookmark("overview");
    assert!(view.set_focus_root(&graph, Some(root)));
    view.set_viewport(ViewportTransform::new(CanvasPoint::new(120.0, 70.0), 1.75).unwrap());
    view.save_bookmark("detail");
    view.save_bookmark("detail");
    assert_eq!(view.bookmarks().len(), 2);
    let bookmark = view.bookmark("detail").unwrap();
    assert_eq!(bookmark.focus_root, Some(root));
    assert_eq!(bookmark.viewport, view.viewport());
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
    assert!(!tick(&mut engine, &mut store, 1.0).needs_tick);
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
fn edit_selection_requests_the_only_visible_selected_node() {
    let mut graph = Graph::<(), (), ()>::new();
    let a = graph.add_node(card(1, 20.0, 30.0));
    let b = graph.add_node(card(2, 220.0, 30.0));
    let mut child = card(3, 400.0, 30.0);
    child.hidden = true;
    let hidden = graph.add_node(child);
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let edit = |engine: &mut CanvasEngine, store: &mut GraphStore| {
        key(engine, store, LogicalKey::F2, ModifiersState::default())
    };
    select_nodes(&mut engine, &store, [hidden]);
    assert!(edit(&mut engine, &mut store).events.is_empty());
    select_nodes(&mut engine, &store, [hidden, a]);
    let effects = edit(&mut engine, &mut store);
    assert_eq!(effects.events, [CanvasEvent::EditRequested(a)]);
    assert!(effects.apply_outcome.is_none() && !effects.needs_tick);
    assert_eq!(engine.editing_node(), None);
    select_nodes(&mut engine, &store, [hidden, a, b]);
    assert!(edit(&mut engine, &mut store).events.is_empty());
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
    let receipt = applied(effects.apply_outcome.unwrap());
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
    let receipt = applied(effects.apply_outcome.unwrap());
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
    let receipt = applied(release(&mut engine, &mut store, gap).apply_outcome.unwrap());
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
                .apply_outcome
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
            |_, request| {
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
        let receipt = applied(effects.apply_outcome.unwrap());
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
            |_, request| {
                let batch = request.default_batch;
                assert_eq!(batch.changes.iter().any(|change| matches!(change,
                    GraphChange::ReorderSiblings { parent: Some(id), ordered_nodes } if *id == parent && ordered_nodes == &expected
                )), exhausted);
                DropCommitOutcome::Unhandled
            },
        );
        let receipt = applied(effects.apply_outcome.unwrap());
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
        let receipt = applied(release(&mut engine, &mut store, pos).apply_outcome.unwrap());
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
            .apply_outcome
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
            .apply_outcome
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
    let idle = frame(&mut engine, &graph, VIEWPORT);
    assert!(idle.edge_plan.resting_edges.is_empty());
    assert!(engine.view().edge_route(edge).is_none());

    let mut before = LayoutSnapshot::default();
    before
        .positions
        .insert(folded, CanvasPoint::new(0.0, 100.0));
    assert!(engine.animate_layout_from_rect_snapshot(&before, &graph));
    let paint = frame(&mut engine, &graph, VIEWPORT).edge_plan;
    assert!(matches!(paint.resting_edges.as_slice(), [item]
        if item.authored_edge() == Some(edge) && item.proxied && matches!(&item.path, EdgePathRef::Dynamic(path) if path.is_finite())));
}

#[test]
fn canvas_label_drag_commits_only_when_both_endpoints_move() {
    use jellyflow::EdgeLabelPlacement;

    for both in [false, true] {
        let mut graph: Graph = Graph::new();
        let first = graph.add_node(card(1, 100.0, 100.0));
        let second = graph.add_node(card(2, 600.0, 100.0));
        let center = CanvasPoint::new(360.0, 175.0);
        let edge = graph.add_edge(
            Edge::between_nodes(first, second)
                .with_label_placement(EdgeLabelPlacement::canvas_point(center)),
        );
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::workflow();
        profile.gestures.alignment_snap_px = None;
        let mut engine = CanvasEngine::new(profile);
        let selected = if both {
            vec![first, second]
        } else {
            vec![first]
        };
        select_nodes(&mut engine, &store, selected);
        start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
        let destination = ViewPoint::new(200.0, 205.0);
        drag_move(&mut engine, &mut store, destination);
        let live = engine.presentation(&store);
        let preview = engine
            .view()
            .resolve_edge_if_moved(
                &store,
                &store.edge(edge).unwrap(),
                &live.dragging_nodes,
                live.drag_delta,
            )
            .unwrap();
        let expected = if both {
            center + live.drag_delta
        } else {
            center
        };
        assert_eq!(preview.path.label.point, expected);
        let receipt = applied(
            release(&mut engine, &mut store, destination)
                .apply_outcome
                .unwrap(),
        );
        assert_eq!(receipt.delta.dirty_edges.contains(&edge), both);
        assert_eq!(
            store.edge(edge).unwrap().label_placement,
            EdgeLabelPlacement::canvas_point(expected)
        );
        let offset = CanvasPoint::new(12.0, 28.0);
        let mut clipboard = store.copy_subgraph([first, second]);
        let (_, pasted) = store.paste_subgraph(&mut clipboard, offset).unwrap();
        assert_eq!(
            store.edge(pasted[0]).unwrap().label_placement,
            EdgeLabelPlacement::canvas_point(expected + offset)
        );
    }
}

#[test]
fn live_proxy_bends_move_only_when_both_document_endpoints_move() {
    for (carry_descendant, waypointed) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let mut graph: Graph = Graph::new();
        let folded = graph.add_node(card(1, 100.0, 100.0).with_collapsed(true));
        let first = graph.add_node(card(2, 240.0, 100.0).with_branch_parent(folded, 0));
        let other = graph.add_node(card(3, 600.0, 200.0));
        let bend = CanvasPoint::new(280.0, 170.0);
        let edge = Edge::between_nodes(first, other).with_kind(EdgeKind::Reference);
        let edge = graph.add_edge(if waypointed {
            edge.with_route(EdgeRoute::polyline())
                .with_waypoints(vec![bend])
        } else {
            edge.with_route(EdgeRoute::orthogonal().with_center(Some(bend)))
        });
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::spatial_hypertext();
        profile.gestures.carry_branch_subtree = carry_descendant;
        profile.gestures.alignment_snap_px = None;
        let mut engine = CanvasEngine::new(profile);
        select_nodes(&mut engine, &store, [folded, other]);
        start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
        let destination = ViewPoint::new(200.0, 205.0);
        drag_move(&mut engine, &mut store, destination);
        let plan = frame(&mut engine, &store, VIEWPORT);
        let presentation = plan.presentation;
        assert_eq!(
            presentation.dragging_nodes.contains(&first),
            carry_descendant
        );
        let item = plan
            .edge_plan
            .resting_edges
            .iter()
            .find(|item| item.authored_edge() == Some(edge))
            .unwrap();
        assert!(item.proxied);
        let EdgePathRef::Dynamic(preview) = &item.path else {
            panic!("Proxy anchors must move with their displayed nodes");
        };
        assert_eq!(
            preview.sample(EdgePathAnchor::Source).unwrap().point,
            CanvasPoint::new(240.0, 205.0),
        );
        let receipt = applied(
            release(&mut engine, &mut store, destination)
                .apply_outcome
                .unwrap(),
        );
        assert_eq!(receipt.delta.dirty_edges.contains(&edge), carry_descendant);
        frame(&mut engine, &store, VIEWPORT);
        assert_eq!(preview, &engine.view().edge_route(edge).unwrap().path);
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
fn canvas_label_follows_hidden_document_endpoints_without_moving_proxy_nodes() {
    use jellyflow::EdgeLabelPlacement;

    let mut graph: Graph = Graph::new();
    let left = graph.add_node(card(1, 100.0, 100.0).with_collapsed(true));
    let right = graph.add_node(card(2, 600.0, 100.0).with_collapsed(true));
    let first = graph.add_node(card(3, 200.0, 240.0).with_branch_parent(left, 0));
    let second = graph.add_node(card(4, 560.0, 240.0).with_branch_parent(right, 0));
    let center = CanvasPoint::new(320.0, 175.0);
    let edge = graph.add_edge(Edge::reference(first, second).with_label("reference"));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.refresh_routes(&graph);
    graph.edges.get_mut(&edge).unwrap().label_placement = EdgeLabelPlacement::canvas_point(center);
    view.sync_graph(&graph);
    let mut presentation = InteractionPresentation::default();
    presentation.dragging_nodes.extend([first, second]);
    presentation.drag_delta = CanvasPoint::new(24.0, -18.0);
    let plan = view.build_edge_paint_plan(&graph, VIEWPORT, &presentation);
    let item = &plan.resting_edges[0];
    assert!(item.proxied);
    let EdgePathRef::Dynamic(path) = &item.path else {
        panic!("Expected a translated canvas label");
    };
    assert_eq!(path.label.point, center + presentation.drag_delta);
    assert_eq!(view.edge_route(edge).unwrap().path.label.point, center);
    graph.edges.get_mut(&edge).unwrap().label_placement = EdgeLabelPlacement::Auto;
    view.sync_graph(&graph);
    let plan = view.build_edge_paint_plan(&graph, VIEWPORT, &presentation);
    assert!(!matches!(
        plan.resting_edges[0].path,
        EdgePathRef::Dynamic(_)
    ));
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
            .with_route(EdgeRoute::polyline())
            .with_waypoints(vec![bend]),
    );
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let mut presentation = InteractionPresentation::default();
    let idle = view.build_edge_paint_plan(&graph, VIEWPORT, &presentation);
    assert!(idle.resting_edges.is_empty() && idle.elevated_edges.is_empty());
    presentation.dragging_nodes.extend([first, second]);
    presentation.drag_delta = CanvasPoint::new(-900.0, 0.0);
    let plan = view.build_edge_paint_plan(&graph, VIEWPORT, &presentation);
    assert_eq!(plan.resting_edges.len(), 1);
    let item = &plan.resting_edges[0];
    assert_eq!(item.authored_edge(), Some(edge));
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
        EdgeRoute::polyline(),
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
        EdgeRoute::polyline(),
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
        let mut selection = Selection::default();
        for edge in edges {
            selection.select_edge(edge, SelectionMode::Add);
        }
        engine.set_selection(&graph, selection);
        let layout = frame(&mut engine, &graph, VIEWPORT);
        for (edge, expected_x) in edges.into_iter().zip([271.0, 249.0]) {
            let item = layout
                .bend_handles
                .iter()
                .find(|item| item.edge == edge)
                .unwrap();
            assert_eq!(item.screen_pos, ViewPoint::new(expected_x, 200.0));
            let path = &engine.view().edge_route(edge).unwrap().path;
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
    fresh.set_structural_connectors(view.structural_connectors());
    fresh.restore_state(before, source);
    for (&root, map) in view.view_layout_overrides() {
        fresh.set_view_layout_overrides(root, map.clone());
    }
    source.for_each_node(&mut |node| {
        let id = node.id;
        assert_eq!(
            view.structural_route(id),
            fresh.structural_route(id),
            "route {id}"
        );
        assert_eq!(view.view_resting_pos(id), fresh.view_resting_pos(id));
        assert_eq!(view.doc_pos(id), fresh.doc_pos(id));
        assert_eq!(
            view.visible_endpoint_or_proxy(id),
            fresh.visible_endpoint_or_proxy(id)
        );
        assert_eq!(
            view.collapsed_descendant_count(id),
            fresh.collapsed_descendant_count(id)
        );
        assert_eq!(
            view.branch_children(Some(id)),
            fresh.branch_children(Some(id))
        );
        assert_eq!(view.container_children(id), fresh.container_children(id));
    });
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
    assert_eq!(
        view.visible_view_edge_ids(source, region),
        fresh.visible_view_edge_ids(source, region)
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
    delta.added_edges.push(second);
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert_ne!(view.edge_route(first).unwrap().path, single);

    delta.added_edges.clear();
    delta.dirty_edges.push(second);
    view.selection_mut()
        .select_edge(second, SelectionMode::Replace);
    let state = view.save_state();
    graph.edges.get_mut(&second).unwrap().hidden = true;
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert!(view.selection().edges.is_empty());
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
    view.selection_mut()
        .select_edge(second, SelectionMode::Replace);
    let state = view.save_state();
    graph.edges.remove(&second);
    delta.dirty_edges.clear();
    delta.removed_edges.push(second);
    assert_delta_parity(&mut view, &graph, state, &delta);
    assert_eq!(view.edge_route(first).unwrap().path, single);
    assert!(view.selection().is_empty());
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
    view.selection_mut().nodes.extend([start, unsynced_node]);
    view.selection_mut().edges.extend([edge, unsynced_edge]);
    let selection = view.selection().clone();
    graph.nodes.get_mut(&start).unwrap().pos.x += 12.0;
    let mut delta = GraphDelta::default();
    delta.dirty_nodes.push(start);
    view.sync_delta(&graph, &delta);
    assert_eq!(view.selection(), &selection);

    graph.edges.get_mut(&edge).unwrap().hidden = true;
    delta.dirty_nodes.clear();
    delta.dirty_edges.push(edge);
    view.sync_delta(&graph, &delta);
    assert_eq!(view.selection().nodes, selection.nodes);
    assert_eq!(
        view.selection().edges.iter().copied().collect::<Vec<_>>(),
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
    view.selection_mut()
        .select_node(node, SelectionMode::Replace);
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
    edge_scans: Cell<usize>,
    edge_reads: Cell<usize>,
}

impl<'a, S> ObservedSource<'a, S> {
    fn new(source: &'a S) -> Self {
        Self {
            source,
            topology_reads: Cell::new(0),
            edge_scans: Cell::new(0),
            edge_reads: Cell::new(0),
        }
    }

    fn count_read(&self) {
        self.topology_reads.set(self.topology_reads.get() + 1);
    }
}

impl<S: GraphSource> GraphSource for ObservedSource<'_, S> {
    fn instance_id(&self) -> Option<u64> {
        self.source.instance_id()
    }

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
        self.edge_reads.set(self.edge_reads.get() + 1);
        self.source.edge(id)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.count_read();
        self.edge_scans.set(self.edge_scans.get() + 1);
        self.source.for_each_edge(f);
    }
}

struct RecordingTarget {
    edge_scans: Cell<usize>,
    store: GraphStore,
    last_batch: Option<ChangeBatch>,
    versioned: bool,
}

impl RecordingTarget {
    fn new(store: GraphStore) -> Self {
        Self {
            store,
            last_batch: None,
            edge_scans: Cell::new(0),
            versioned: true,
        }
    }

    fn without_revisions(mut self) -> Self {
        self.versioned = false;
        self
    }
}

impl GraphSource for RecordingTarget {
    fn source_id(&self) -> GraphId {
        self.store.source_id()
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        self.versioned.then_some(self.store.revisions())
    }

    fn policy(&self) -> GraphPolicy {
        self.store.policy()
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.store.node(id)
    }

    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.store.for_each_node(f);
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.store.edge(id)
    }

    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.edge_scans.set(self.edge_scans.get() + 1);
        self.store.for_each_edge(f);
    }
}

impl GraphCommandTarget for RecordingTarget {
    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        let transported = json_roundtrip(batch);
        assert_eq!(&transported, batch);
        let outcome = self.store.apply_change_batch(&transported);
        self.last_batch = Some(transported);
        outcome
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
    let receipt = applied(effects.apply_outcome.unwrap());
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
    let mut profile = CanvasProfile::mindmap();
    profile.gestures.alignment_snap_px = None;
    profile.scene.minimap_size = ViewSize::new(180.0, 160.0);
    let mut engine = CanvasEngine::new(profile);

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
    start_drag(&mut engine, &mut store, ViewPoint::new(120.0, 140.0));
    for y in [165.0, 174.0, 168.0, gap.y] {
        drag_move(&mut engine, &mut store, ViewPoint::new(gap.x, y));
        assert!(
            matches!(engine.presentation(&store).drop_preview.unwrap().intent,
            DropIntent::InsertSibling { parent: Some(parent), .. } if parent == next_root)
        );
    }
    let layout = frame(&mut engine, &store, VIEWPORT);
    let presentation = layout.presentation;
    assert_eq!(presentation.dragging_nodes.len(), ROWS as usize);
    assert!(layout.foreground_nodes.iter().any(|item| item.id == root));
    assert!(layout.foreground_nodes.len() < 100);

    let projection = layout.minimap_projection.unwrap();
    let mut minimap_options = MiniMapOptions::default();
    minimap_options.max_edges = Some(64);
    let minimap = build_minimap_scene(
        &store,
        engine.view(),
        &presentation,
        VIEWPORT,
        projection,
        minimap_options,
    );
    assert_eq!(minimap.nodes.len(), 5_000);
    assert_eq!(minimap.edges.len(), 64);
    let live_rect = engine
        .view()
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
    let receipt = applied(release(&mut engine, &mut store, gap).apply_outcome.unwrap());
    assert!(
        (1..=ROWS)
            .map(NodeId::from_u64)
            .all(|id| receipt.delta.dirty_nodes.contains(&id))
    );
    assert!(receipt.delta.hierarchy_changed);
    assert_eq!(store.node(root).unwrap().branch_parent, Some(next_root));
    assert_eq!(
        &engine.view().branch_children(Some(next_root))[..3],
        [NodeId::from_u64(102), root, NodeId::from_u64(103)]
    );
    assert!(engine.animate_layout_from(&before, &store));
    let target = ViewportTransform::new(CanvasPoint::new(-140.0, -25.0), 0.8).unwrap();
    assert!(
        engine
            .animate_viewport_to(target, ViewportTransition::FAST)
            .needs_tick
    );
    assert_eq!(engine.viewport_destination(), target);
    assert_ne!(engine.viewport(), target);
    assert!(
        engine
            .presentation(&store)
            .node_visual_overrides
            .contains_key(&root)
    );
    for _ in 0..120 {
        if !engine.needs_tick() {
            break;
        }
        tick(&mut engine, &mut store, 1.0 / 60.0);
    }
    assert_eq!(engine.viewport(), target);
    assert!(engine.presentation(&store).node_visual_overrides.is_empty());
    assert!(!engine.needs_tick());
    let idle = tick(&mut engine, &mut store, 1.0 / 60.0);
    assert!(!idle.needs_tick && !idle.redraw);
}

#[test]
fn seeded_gestures_and_graph_deltas_keep_engine_and_store_consistent() {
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
    let output = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    graph.add_edge(
        Edge::between_nodes(child, b)
            .with_kind(EdgeKind::Reference)
            .with_id(EdgeId::from_u64(1)),
    );
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    let mut profile = CanvasProfile::mindmap();
    profile.gestures.alignment_snap_px = None;
    profile.drop.merge_mode = DropMergeMode::CenterZone;
    profile.connection.empty_wire_drop = EmptyWireDropPolicy::EmitWireDrop;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    let mut steps = [
        Step::Tool(ToolMode::Select),
        Step::Tool(ToolMode::Hand),
        Step::Tool(ToolMode::Connect),
        Step::Tool(ToolMode::Lasso),
        Step::Tool(ToolMode::Cut),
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
            let rect = engine.view().node_rect(&store, a).unwrap();
            let viewport = engine.viewport();
            let start = viewport
                .screen_point_for_canvas(rect.center().unwrap())
                .unwrap();
            let target = viewport
                .screen_point_for_canvas(CanvasPoint::new(520.0, 160.0))
                .unwrap();
            let shifted = ViewPoint::new(start.x, start.y + 90.0 + jitter);
            let before = engine.view().save_state();
            engine.set_tool_mode(ToolMode::Select);
            match step {
                Step::Tool(mode) => {
                    engine.set_tool_mode(mode);
                    match mode {
                        ToolMode::Select => {
                            start_drag(&mut engine, &mut store, start);
                            drag_move(&mut engine, &mut store, shifted);
                            assert!(engine.presentation(&store).dragging_nodes.contains(&a));
                            let mut wrong = pointer(shifted);
                            wrong.button = PointerButton::Right;
                            let wrong_button = engine.dispatch(
                                &mut store,
                                CanvasInput::PointerUp(wrong),
                                input_context(),
                            );
                            assert!(wrong_button.apply_outcome.is_none());
                            assert_eq!(engine.captured_button(), Some(PointerButton::Left));
                            let escape = key(
                                &mut engine,
                                &mut store,
                                LogicalKey::Escape,
                                ModifiersState::default(),
                            );
                            assert_eq!(escape.capture, PointerCaptureEffect::Release);
                            assert!(
                                escape.apply_outcome.is_none()
                                    && release(&mut engine, &mut store, shifted)
                                        .apply_outcome
                                        .is_none()
                            );
                        }
                        ToolMode::Hand => {
                            start_drag(&mut engine, &mut store, start);
                            let end = ViewPoint::new(start.x + jitter, start.y - jitter);
                            drag_move(&mut engine, &mut store, end);
                            assert!(
                                release(&mut engine, &mut store, end)
                                    .apply_outcome
                                    .is_none()
                            );
                            assert_ne!(engine.viewport(), viewport);
                            assert_eq!(engine.view().node_rect(&store, a), Some(rect));
                        }
                        ToolMode::Connect => {
                            let use_ports = round % 2 == 0;
                            let (from, to) = if use_ports {
                                engine.set_selection(&store, Selection::default());
                                let plan = frame(&mut engine, &store, VIEWPORT);
                                let port_pos = |port| {
                                    let anchor = engine.view().port_anchor(&store, port).unwrap();
                                    let pos =
                                        viewport.screen_point_for_canvas(anchor.point).unwrap();
                                    assert_eq!(
                                        plan.hit_plan.pick(engine.view(), &store, pos),
                                        HitTarget::Port(port)
                                    );
                                    pos
                                };
                                (port_pos(output), port_pos(input))
                            } else {
                                (start, target)
                            };
                            start_drag(&mut engine, &mut store, from);
                            drag_move(&mut engine, &mut store, to);
                            let wire = engine.presentation(&store).connection_preview.unwrap();
                            let (endpoint, decision) = wire.target.unwrap();
                            assert!(decision.is_allowed());
                            assert_eq!((wire.from.node, endpoint.node), (a, b));
                            assert_eq!(wire.from.anchor.port_id(), use_ports.then_some(output));
                            assert_eq!(endpoint.anchor.port_id(), use_ports.then_some(input));
                            if use_ports {
                                assert_eq!(engine.port_compatibility(&store, input), Some(true));
                                assert_eq!(engine.port_compatibility(&store, output), None);
                            }
                            let receipt = applied(
                                release(&mut engine, &mut store, to).apply_outcome.unwrap(),
                            );
                            let [edge] = receipt.delta.added_edges.as_slice() else {
                                panic!("expected one added wire");
                            };
                            let edge = store.edge(*edge).unwrap();
                            assert_eq!((edge.source, edge.target), (a, b));
                            assert_eq!(
                                (edge.source_anchor, edge.target_anchor),
                                (wire.from.anchor, endpoint.anchor)
                            );
                            assert!(store.undo());
                            engine.sync(&store);

                            let empty = ViewPoint::new(start.x + 150.0, start.y - 62.0);
                            start_drag(&mut engine, &mut store, from);
                            drag_move(&mut engine, &mut store, empty);
                            let dropped = release(&mut engine, &mut store, empty);
                            assert!(
                                matches!(dropped.events.as_slice(), [CanvasEvent::WireDropped(wire)]
                                if wire.from.node == a && wire.from.anchor.port_id() == use_ports.then_some(output))
                            );
                            assert!(dropped.apply_outcome.is_none());
                        }
                        ToolMode::Lasso => {
                            let corner = ViewPoint::new(start.x - 55.0, start.y - 35.0);
                            start_drag(&mut engine, &mut store, corner);
                            for (x, y) in
                                [(55.0, -35.0), (55.0, 35.0), (-55.0, 35.0), (-55.0, -35.0)]
                            {
                                drag_move(
                                    &mut engine,
                                    &mut store,
                                    ViewPoint::new(start.x + x, start.y + y),
                                );
                            }
                            assert!(engine.presentation(&store).lasso_polygon.len() >= 4);
                            assert!(
                                release(&mut engine, &mut store, corner)
                                    .apply_outcome
                                    .is_none()
                            );
                            assert!(engine.view().selection().nodes.contains(&a));
                        }
                        ToolMode::Cut => {
                            start_drag(&mut engine, &mut store, start);
                            drag_move(&mut engine, &mut store, shifted);
                            assert!(!engine.presentation(&store).cut_polyline.is_empty());
                            release(&mut engine, &mut store, shifted);
                        }
                        ToolMode::Passthrough => {
                            let ignored = press(&mut engine, &mut store, start);
                            assert_eq!(ignored.capture, PointerCaptureEffect::NoChange);
                            assert!(
                                release(&mut engine, &mut store, shifted)
                                    .apply_outcome
                                    .is_none()
                            );
                            assert_eq!(engine.view().save_state(), before);
                        }
                        _ => {}
                    }
                }
                Step::ExternalDrop(commit) => {
                    let payload = format!("excerpt-{round}");
                    engine.dispatch(
                        &mut store,
                        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                            payload_id: payload.clone(),
                            sample: pointer(target),
                        }),
                        input_context(),
                    );
                    let motion = engine.dispatch(
                        &mut store,
                        CanvasInput::ExternalDrag(ExternalDragInput::Move(pointer(
                            ViewPoint::new(2.0, 400.0),
                        ))),
                        input_context(),
                    );
                    assert!(motion.needs_tick);
                    let drop = CanvasInput::ExternalDrag(ExternalDragInput::Drop(pointer(start)));
                    if commit {
                        let muted = store.node(a).unwrap().muted;
                        let result = engine.dispatch_with_drop_handler(
                            &mut store,
                            drop,
                            input_context(),
                            |source, request| {
                                assert_eq!(
                                    request.preview.intent,
                                    DropIntent::MergeInto { target: a }
                                );
                                assert!(
                                    request.drag_roots.is_empty()
                                        && request.dragging_nodes.is_empty()
                                );
                                assert_eq!(request.external_payload_id.as_ref(), Some(&payload));
                                let mut batch = request.default_batch;
                                assert!(batch.is_empty());
                                batch.changes.push(GraphChange::SetNodesMuted {
                                    nodes: vec![a],
                                    muted: !muted,
                                });
                                DropCommitOutcome::from_apply(
                                    source.apply_change_batch(&batch),
                                    true,
                                )
                            },
                        );
                        assert!(
                            matches!(result.events.as_slice(), [CanvasEvent::DropRequested { .. }, CanvasEvent::DropCommitted { preview, drag_roots, dragging_nodes, external_payload_id: Some(id) }]
                            if preview.intent == (DropIntent::MergeInto { target: a }) && drag_roots.is_empty() && dragging_nodes.is_empty() && id == &payload)
                        );
                        assert_eq!(
                            applied(result.apply_outcome.unwrap()).delta.dirty_nodes,
                            [a]
                        );
                        assert_eq!(store.node(a).unwrap().muted, !muted);
                        assert!(store.undo());
                        assert_eq!(store.node(a).unwrap().muted, muted);
                        engine.sync(&store);
                    } else {
                        engine.dispatch(
                            &mut store,
                            CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
                            input_context(),
                        );
                        let result = engine.dispatch(&mut store, drop, input_context());
                        assert!(result.events.is_empty() && result.apply_outcome.is_none());
                    }
                }
                Step::ResizeEscape => {
                    engine.select_node(&store, Some(a));
                    let handle = resize_handle_pos(&mut engine, &store, a, ResizeHandle::Right);
                    let end = ViewPoint::new(handle.x + jitter + 80.0, handle.y);
                    start_drag(&mut engine, &mut store, handle);
                    drag_move(&mut engine, &mut store, end);
                    assert!(
                        engine
                            .presentation(&store)
                            .resizing_node
                            .is_some_and(|preview| preview.node == a)
                    );
                    let cancel = key(
                        &mut engine,
                        &mut store,
                        LogicalKey::Escape,
                        ModifiersState::default(),
                    );
                    assert_eq!(cancel.capture, PointerCaptureEffect::Release);
                    assert!(
                        cancel.apply_outcome.is_none()
                            && release(&mut engine, &mut store, end)
                                .apply_outcome
                                .is_none()
                    );
                    assert_eq!(engine.view().node_rect(&store, a), Some(rect));
                }
                Step::StaleDrop => {
                    let expected = store.revisions();
                    let original = store.node(a).unwrap().pos;
                    start_drag(&mut engine, &mut store, start);
                    drag_move(&mut engine, &mut store, shifted);
                    let collapsed = store.node(b).unwrap().collapsed;
                    store.set_collapsed(b, !collapsed).unwrap();
                    engine.sync(&store);
                    let actual = store.revisions();
                    let rejected = release(&mut engine, &mut store, shifted);
                    let error = CommitError::StaleRevision {
                        expected_topology: Some(expected.topology),
                        actual_topology: actual.topology,
                        expected_geometry: Some(expected.geometry),
                        actual_geometry: actual.geometry,
                    };
                    assert_eq!(
                        rejected.apply_outcome,
                        Some(ApplyOutcome::Rejected(error.clone()))
                    );
                    assert_eq!(rejected.events, [CanvasEvent::MutationRejected(error)]);
                    assert_eq!(store.revisions(), actual);
                    assert_eq!(store.node(a).unwrap().pos, original);
                    assert_eq!(store.node(b).unwrap().collapsed, !collapsed);
                }
                Step::Move => {
                    let mut incremental = engine.view().clone();
                    let pos = CanvasPoint::new(150.0 + jitter, 140.0 + round as f32);
                    let receipt = applied(
                        engine.command(&mut store, vec![GraphChange::MoveNodes(vec![(a, pos)])]),
                    );
                    assert_eq!(receipt.delta.dirty_nodes, [a]);
                    assert_delta_parity(&mut incremental, &store, before, &receipt.delta);
                    assert_eq!(engine.view().save_state(), incremental.save_state());
                    assert_eq!(
                        engine.view().node_rect(&store, a),
                        incremental.node_rect(&store, a)
                    );
                }
                Step::Reparent => {
                    let mut incremental = engine.view().clone();
                    let parent = if store.node(child).unwrap().branch_parent == Some(a) {
                        b
                    } else {
                        a
                    };
                    let receipt = applied(engine.command(
                        &mut store,
                        vec![GraphChange::ReparentBranch {
                            node: child,
                            parent: Some(parent),
                            sibling_order: 0,
                            side: None,
                        }],
                    ));
                    let mut delta = receipt.delta;
                    assert_eq!(delta.dirty_nodes, [child]);
                    assert!(delta.hierarchy_changed);
                    delta.hierarchy_changed = round % 2 == 0;
                    assert_delta_parity(&mut incremental, &store, before, &delta);
                    assert_eq!(engine.view().save_state(), incremental.save_state());
                    assert_eq!(
                        engine.view().build_outline_projection(),
                        incremental.build_outline_projection()
                    );
                }
                Step::AddDelete => {
                    let mut incremental = engine.view().clone();
                    let temporary = store
                        .add_node(card(1 + round, rect.left(), rect.top()))
                        .unwrap();
                    let mut delta = GraphDelta::default();
                    delta.added_nodes.push(temporary);
                    assert_delta_parity(&mut incremental, &store, before, &delta);
                    engine.sync(&store);
                    assert_eq!(engine.view().save_state(), incremental.save_state());
                    assert_eq!(engine.view().draw_order().last(), Some(&temporary));
                    assert_eq!(engine.view().pick_node(&store, start), Some(temporary));
                    let mut selection = engine.view().selection().clone();
                    selection.select_node(temporary, SelectionMode::Add);
                    engine.set_selection(&store, selection.clone());
                    *incremental.selection_mut() = selection;
                    let before_delete = incremental.save_state();
                    let receipt = applied(engine.command(
                        &mut store,
                        vec![GraphChange::Delete {
                            nodes: vec![temporary],
                            edges: Vec::new(),
                        }],
                    ));
                    assert_eq!(receipt.delta.removed_nodes, [temporary]);
                    assert_delta_parity(&mut incremental, &store, before_delete, &receipt.delta);
                    assert_eq!(engine.view().save_state(), incremental.save_state());
                    assert!(!engine.view().selection().nodes.contains(&temporary));
                }
            }
            let idle = engine.presentation(&store);
            assert!(
                idle.drop_preview.is_none()
                    && idle.resizing_node.is_none()
                    && idle.connection_preview.is_none()
            );
            assert!(idle.dragging_nodes.is_empty() && idle.lasso_polygon.is_empty());
            assert!(engine.captured_button().is_none() && !engine.needs_tick());
            assert!(engine.viewport().is_valid());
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
            route: EdgeRoute::polyline(),
            waypoints: Some(vec![pos]),
        },
        GraphChange::Delete {
            nodes: vec![a],
            edges: vec![edge],
        },
    ];
    assert_eq!(json_roundtrip(&changes), changes);
    let batch = ChangeBatch::new(changes)
        .with_source_id(GraphId::from_u64(10))
        .with_expected_topology_rev(u64::MAX)
        .with_expected_geometry_rev(42);
    assert_eq!(json_roundtrip(&batch), batch);
}

fn assert_painted_proxies(
    frame: &FramePlan,
    view: &CanvasView,
    expected_anchor: CanvasPoint,
    dynamic: bool,
) {
    let edges: Vec<_> = frame
        .edge_plan
        .resting_edges
        .iter()
        .chain(&frame.edge_plan.elevated_edges)
        .collect();
    assert_eq!(edges.len(), 2);
    for (id, endpoint) in [(1, EdgePathAnchor::Source), (2, EdgePathAnchor::Target)] {
        let item = edges
            .iter()
            .find(|item| item.authored_edge() == Some(EdgeId::from_u64(id)))
            .unwrap();
        assert!(item.proxied);
        assert_eq!(matches!(item.path, EdgePathRef::Dynamic(_)), dynamic);
        let path = item.path.path(view).unwrap();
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
    let mut target =
        RecordingTarget::new(GraphStore::new(json_roundtrip(&graph)).with_policy(policy));
    let mut initial = CanvasView::new();
    initial.sync_graph(&target);
    assert!(initial.set_view_collapsed(&target, focus, Some(false)));
    assert!(initial.set_view_collapsed(&target, folded, Some(true)));
    assert!(initial.set_focus_root(&target, Some(focus)));
    initial
        .selection_mut()
        .select_node(folded, SelectionMode::Replace);
    initial
        .selection_mut()
        .select_edge(EdgeId::from_u64(2), SelectionMode::Add);
    assert!(initial.bring_to_front(folded));
    let state = json_roundtrip(&initial.save_state());
    assert_eq!(state, initial.save_state());
    assert_eq!(state.fold_overrides.get(&focus), Some(&false));
    assert_eq!(state.fold_overrides.get(&folded), Some(&true));
    assert_eq!(state.focus_root, Some(focus));

    let mut profile = CanvasProfile::mindmap();
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    assert!(engine.restore_view_state(&target, state.clone()).redraw);
    let panned = ViewportTransform::new(CanvasPoint::new(-1100.0, 0.0), 1.0).unwrap();
    let card_center = ViewPoint::new(140.0, 120.0);
    assert_eq!(engine.view().save_state(), state);
    assert!(!engine.view().is_node_effectively_visible(outside));
    assert_eq!(
        engine.view().visible_endpoint_or_proxy(first_hidden),
        Some(folded)
    );
    assert_eq!(engine.view().collapsed_descendant_count(folded), 2);

    let culled = frame(&mut engine, &target, VIEWPORT).edge_plan;
    assert!(culled.resting_edges.is_empty() && culled.elevated_edges.is_empty());
    engine.set_viewport(panned);
    let mount = engine.begin_frame(&target, VIEWPORT);
    let measured_size = CanvasSize::new(140.0, 40.0);
    let measured = engine.finish_frame(
        &target,
        mount,
        [NodeMeasurement::new(
            folded,
            measured_size,
            PortMeasurement::Unreported,
        )],
    );
    assert_eq!(engine.view().node_size(folded), Some(measured_size));
    assert_painted_proxies(
        &measured,
        engine.view(),
        CanvasPoint::new(1340.0, 120.0),
        false,
    );

    let expected_revisions = target.revisions().unwrap();
    start_drag(&mut engine, &mut target, card_center);
    engine.set_viewport(ViewportTransform::default());
    let destination = ViewPoint::new(440.0, 120.0);
    drag_move(&mut engine, &mut target, destination);
    let mount = engine.begin_frame(&target, VIEWPORT);
    let item = mount
        .foreground_nodes
        .iter()
        .find(|item| item.id == folded)
        .unwrap();
    assert!(item.moving && !item.accepts_canonical_measurement());
    let drag = engine.finish_frame(
        &target,
        mount,
        [NodeMeasurement::new(
            folded,
            CanvasSize::new(260.0, 120.0),
            PortMeasurement::Unreported,
        )],
    );
    assert!(drag.presentation.dragging_nodes.contains(&first_hidden));
    assert_eq!(engine.view().node_size(folded), Some(measured_size));
    assert_painted_proxies(&drag, engine.view(), CanvasPoint::new(540.0, 120.0), true);

    let receipt = applied(
        release(&mut engine, &mut target, destination)
            .apply_outcome
            .unwrap(),
    );
    assert_eq!(
        receipt.delta.dirty_nodes,
        [folded, first_hidden, second_hidden]
    );
    let batch = target.last_batch.as_ref().unwrap();
    assert_eq!(batch.source_id, Some(target.source_id()));
    assert_eq!(
        batch.expected_topology_rev,
        Some(expected_revisions.topology)
    );
    assert_eq!(
        batch.expected_geometry_rev,
        Some(expected_revisions.geometry)
    );
    assert_eq!(target.node(first_hidden).unwrap().pos.x, 660.0);
    let idle = frame(&mut engine, &target, VIEWPORT);
    assert_painted_proxies(&idle, engine.view(), CanvasPoint::new(540.0, 120.0), false);

    applied(engine.command(
        &mut target,
        vec![GraphChange::MoveNodes(vec![(
            folded,
            CanvasPoint::new(1200.0, 100.0),
        )])],
    ));
    engine.set_viewport(panned);
    let handle = resize_handle_pos(&mut engine, &target, folded, ResizeHandle::Right);
    assert_eq!(handle, ViewPoint::new(240.0, 120.0));
    start_drag(&mut engine, &mut target, handle);
    engine.set_viewport(ViewportTransform::default());
    let wide_viewport = ViewSize::new(1600.0, 800.0);
    let sample = pointer_at(ViewPoint::new(1420.0, 120.0), wide_viewport);
    assert!(
        engine
            .dispatch(
                &mut target,
                CanvasInput::PointerMove(sample),
                input_context()
            )
            .redraw
    );
    let mount = engine.begin_frame(&target, wide_viewport);
    let preview_rect = mount.presentation.resizing_node.unwrap().rect;
    let item = mount
        .foreground_nodes
        .iter()
        .find(|item| item.id == folded)
        .unwrap();
    assert_eq!(item.lod, NodeLod::Full);
    assert!(item.resizing);
    assert!(!item.accepts_canonical_measurement());
    let resize = engine.finish_frame(
        &target,
        mount,
        [NodeMeasurement::new(
            folded,
            preview_rect.size,
            PortMeasurement::Unreported,
        )],
    );
    assert_painted_proxies(
        &resize,
        engine.view(),
        CanvasPoint::new(1420.0, 120.0),
        true,
    );
    assert_eq!(engine.view().node_size(folded), Some(measured_size));
    let cancel = key(
        &mut engine,
        &mut target,
        LogicalKey::Escape,
        ModifiersState::default(),
    );
    assert_eq!(cancel.capture, PointerCaptureEffect::Release);
    assert!(cancel.apply_outcome.is_none());
    assert_eq!(
        engine.view().node_rect(&target, folded).unwrap().size.width,
        140.0
    );
    assert!(!engine.needs_tick());

    applied(engine.command(
        &mut target,
        vec![GraphChange::MoveNodes(vec![(
            folded,
            CanvasPoint::new(700.0, 100.0),
        )])],
    ));
    let before = engine.capture_layout_snapshot(&target);
    applied(engine.command(
        &mut target,
        vec![GraphChange::MoveNodes(vec![(
            folded,
            CanvasPoint::new(1350.0, 100.0),
        )])],
    ));
    assert!(engine.animate_layout_from(&before, &target));
    let mut prev_x = 700.0;
    for _ in 0..60 {
        if !engine.needs_tick() {
            break;
        }
        let motion = frame(&mut engine, &target, VIEWPORT);
        let x = motion.presentation.node_visual_overrides[&folded].x;
        assert!((prev_x..1350.0).contains(&x));
        assert_painted_proxies(
            &motion,
            engine.view(),
            CanvasPoint::new(x + 140.0, 120.0),
            true,
        );
        prev_x = x;
        tick(&mut engine, &mut target, 1.0 / 60.0);
    }
    assert!(prev_x > 700.0);
    assert!(!engine.needs_tick());
    let culled = frame(&mut engine, &target, VIEWPORT).edge_plan;
    assert!(culled.resting_edges.is_empty() && culled.elevated_edges.is_empty());
    engine.set_viewport(panned);
    let idle = frame(&mut engine, &target, VIEWPORT);
    assert_painted_proxies(&idle, engine.view(), CanvasPoint::new(1490.0, 120.0), false);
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

    assert!(!tick(&mut engine, &mut store, 1.0).needs_tick);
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
    assert_eq!(store.graph().nodes[&child].draggable, Some(false));
    let receipt = applied(engine.dissolve_node(&mut store, child));
    assert_eq!(receipt.delta.removed_nodes, [child]);
    assert_eq!(receipt.delta.removed_edges, [edge]);
    assert!(!store.graph().nodes.contains_key(&child));
    assert!(store.undo());
    assert!(store.graph().nodes.contains_key(&child));
}

#[test]
fn drag_roots_separates_carried_subtree_and_collapses_selected_descendants() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 100.0, 100.0));
    let child = graph.add_node(card(2, 220.0, 100.0).with_branch_parent(root, 0));
    let leaf = graph.add_node(card(3, 340.0, 100.0).with_branch_parent(child, 0));
    let target = graph.add_node(card(4, 100.0, 300.0));
    let mut locked = card(5, 500.0, 100.0);
    locked.draggable = Some(false);
    let locked = graph.add_node(locked);
    let mut store = GraphStore::new(graph);

    let mut profile = jellyflow::CanvasProfile::mindmap();
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    profile.drop.single_node_reparent_only = true;
    profile.drop.single_node_merge_only = true;
    let mut engine = CanvasEngine::new(profile);

    // Selecting only root carries [root, child, leaf], but drag_roots stays {root}.
    select_nodes(&mut engine, &store, [root]);
    start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
    drag_move(&mut engine, &mut store, ViewPoint::new(140.0, 320.0));
    let pres = engine.presentation(&store);
    assert_eq!(pres.drag_roots.iter().copied().collect::<Vec<_>>(), [root]);
    assert_eq!(
        pres.dragging_nodes.iter().copied().collect::<Vec<_>>(),
        [root, child, leaf]
    );
    let alt = ModifiersState::new(false, true, false, false, false);
    let mod_effects = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(alt),
        input_context(),
    );
    assert!(mod_effects.redraw);
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::MergeInto { target }
    );
    let up = engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::PointerUp(PointerSample::new(
            ViewPoint::new(140.0, 320.0),
            PointerButton::Left,
            alt,
            VIEWPORT,
            0.0,
            1,
        )),
        input_context(),
        |source, request| {
            assert_eq!(request.preview.intent, DropIntent::MergeInto { target });
            assert_eq!(request.drag_roots, [root]);
            assert_eq!(request.dragging_nodes, [root, child, leaf]);
            assert!(request.external_payload_id.is_none());
            let mut batch = request.default_batch;
            batch.changes.push(GraphChange::SetNodesMuted {
                nodes: vec![target],
                muted: true,
            });
            DropCommitOutcome::from_apply(source.apply_change_batch(&batch), true)
        },
    );
    assert!(up.events.iter().any(|event| matches!(
        event,
        CanvasEvent::DropCommitted {
            drag_roots,
            dragging_nodes,
            ..
        } if drag_roots == &[root] && dragging_nodes == &[root, child, leaf]
    )));
    assert!(store.undo());

    // Selecting both root and its branch child collapses drag_roots to {root} when carrying subtrees.
    select_nodes(&mut engine, &store, [root, child]);
    start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
    drag_move(&mut engine, &mut store, ViewPoint::new(140.0, 320.0));
    let pres = engine.presentation(&store);
    assert_eq!(pres.drag_roots.iter().copied().collect::<Vec<_>>(), [root]);
    assert_eq!(
        pres.dragging_nodes.iter().copied().collect::<Vec<_>>(),
        [root, child, leaf]
    );
    assert!(matches!(
        pres.drop_preview.unwrap().intent,
        DropIntent::AsChild { parent, .. } if parent == target
    ));
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());

    // Mixing a locked card excludes the locked card from drag_roots while blocking single-node drops.
    select_nodes(&mut engine, &store, [root, locked]);
    start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
    drag_move(&mut engine, &mut store, ViewPoint::new(140.0, 320.0));
    let pres = engine.presentation(&store);
    assert_eq!(pres.drag_roots.iter().copied().collect::<Vec<_>>(), [root]);
    assert!(!pres.dragging_nodes.contains(&locked));
    assert!(matches!(
        pres.drop_preview.unwrap().intent,
        DropIntent::Canvas { .. }
    ));
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());

    // With alt_disables_drag_carry = false, starting a drag while holding Alt still carries subtree.
    profile.gestures.alt_disables_drag_carry = false;
    engine.set_profile(profile);
    select_nodes(&mut engine, &store, [root]);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(PointerSample::new(
            ViewPoint::new(140.0, 120.0),
            PointerButton::Left,
            alt,
            VIEWPORT,
            0.0,
            1,
        )),
        input_context(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(PointerSample::new(
            ViewPoint::new(140.0, 320.0),
            PointerButton::Left,
            alt,
            VIEWPORT,
            0.1,
            0,
        )),
        input_context(),
    );
    let pres = engine.presentation(&store);
    assert_eq!(pres.drag_roots.iter().copied().collect::<Vec<_>>(), [root]);
    assert_eq!(
        pres.dragging_nodes.iter().copied().collect::<Vec<_>>(),
        [root, child, leaf]
    );
    assert_eq!(
        pres.drop_preview.unwrap().intent,
        DropIntent::MergeInto { target }
    );
}

#[test]
fn stationary_modifiers_changed_refreshes_drag_resize_bend_and_external_drag() {
    let mut graph: Graph = Graph::new();
    let mut a_node = card(1, 100.0, 100.0).with_fixed_size(CanvasSize::new(160.0, 80.0));
    a_node.resizable = Some(true);
    let a = graph.add_node(a_node);
    let b = graph.add_node(card(2, 340.0, 100.0));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Orthogonal {
        center: None,
        offset: 20.0,
        step_position: 0.5,
    }));
    let mut store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::mindmap();
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    profile.gestures.grid_snap = Some(CanvasSize::new(20.0, 20.0));
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    let none = ModifiersState::default();
    let alt = ModifiersState::new(false, true, false, false, false);
    let shift = ModifiersState::new(true, false, false, false, false);

    // 1. Card drag: stationary Alt toggles AltOnly merge even over the outer 36% edge;
    //    stationary Shift toggles axis-lock; duplicate modifiers cause zero redraw.
    start_drag(&mut engine, &mut store, ViewPoint::new(140.0, 120.0));
    // Hover over b's left 20% edge (b is at x=340..420, y=100..140 -> x=352, y=120).
    drag_move(&mut engine, &mut store, ViewPoint::new(352.0, 120.0));
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::AsChild {
            parent: b,
            side: BranchSide::Left
        }
    );
    let to_alt = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(alt),
        input_context(),
    );
    assert!(to_alt.redraw);
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::MergeInto { target: b }
    );
    let dup_alt = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(alt),
        input_context(),
    );
    assert!(!dup_alt.redraw);
    let back_none = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(none),
        input_context(),
    );
    assert!(back_none.redraw);
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::AsChild {
            parent: b,
            side: BranchSide::Left
        }
    );
    drag_move(&mut engine, &mut store, ViewPoint::new(200.0, 173.0));
    let before_shift = engine.presentation(&store).drag_delta;
    assert!(before_shift.y.abs() > 1.0);
    let to_shift = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(shift),
        input_context(),
    );
    assert!(to_shift.redraw);
    assert_eq!(engine.presentation(&store).drag_delta.y, 0.0);
    assert!(!engine.presentation(&store).alignment_guides.is_empty());
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());

    // 2. Node resize: stationary Shift toggles aspect-ratio lock.
    select_nodes(&mut engine, &store, [a]);
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    let br = frame
        .resize_handles
        .iter()
        .find(|h| h.node == a && h.handle == ResizeHandle::BottomRight)
        .unwrap()
        .screen_pos;
    press(&mut engine, &mut store, br);
    drag_move(
        &mut engine,
        &mut store,
        ViewPoint::new(br.x + 80.0, br.y + 10.0),
    );
    let free_size = engine.presentation(&store).resizing_node.unwrap().size();
    assert!((free_size.width / free_size.height - 2.0).abs() > 0.2);
    let locked = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(shift),
        input_context(),
    );
    assert!(locked.redraw);
    let locked_size = engine.presentation(&store).resizing_node.unwrap().size();
    assert!((locked_size.width / locked_size.height - 2.0).abs() < 0.05);
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());

    // 3. Edge bend: stationary Alt toggles grid snap bypass.
    let mut edge_sel = Selection::default();
    edge_sel.edges.insert(edge);
    engine.set_selection(&store, edge_sel);
    let mount = engine.begin_frame(&store, VIEWPORT);
    let frame = engine.finish_frame(&store, mount, []);
    let bend_pos = frame
        .bend_handles
        .iter()
        .find(|h| h.edge == edge)
        .unwrap()
        .screen_pos;
    press(&mut engine, &mut store, bend_pos);
    drag_move(
        &mut engine,
        &mut store,
        ViewPoint::new(bend_pos.x + 13.0, bend_pos.y + 7.0),
    );
    let snapped_center = engine
        .presentation(&store)
        .bending_edge
        .unwrap()
        .route
        .center()
        .unwrap();
    assert_eq!(snapped_center.x % 20.0, 0.0);
    let unsnapped = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(alt),
        input_context(),
    );
    assert!(unsnapped.redraw);
    let raw_center = engine
        .presentation(&store)
        .bending_edge
        .unwrap()
        .route
        .center()
        .unwrap();
    assert_ne!(raw_center.x % 20.0, 0.0);
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());

    // 4. External drag: stationary Alt flips MergeInto and presentation exposes external_payload_id.
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "excerpt-1".into(),
            sample: pointer(ViewPoint::new(352.0, 120.0)),
        }),
        input_context(),
    );
    let pres = engine.presentation(&store);
    assert_eq!(pres.external_payload_id.as_deref(), Some("excerpt-1"));
    assert_eq!(
        pres.drop_preview.unwrap().intent,
        DropIntent::AsChild {
            parent: b,
            side: BranchSide::Left
        }
    );
    let ext_alt = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(alt),
        input_context(),
    );
    assert!(ext_alt.redraw);
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::MergeInto { target: b }
    );
    let ext_none = engine.dispatch(
        &mut store,
        CanvasInput::ModifiersChanged(none),
        input_context(),
    );
    assert!(ext_none.redraw);
    assert_eq!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::AsChild {
            parent: b,
            side: BranchSide::Left
        }
    );
}

#[test]
fn viewport_motion_layout_animation_settled_and_lod_signals() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(100.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 90.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.scene.compact_zoom = Some(0.55);
    profile.scene.overview_zoom = Some(0.28);
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, VIEWPORT);
    let _ = engine.finish_frame(&store, mount, []);

    // Resting state: idle camera, idle layout animation, Full LOD.
    assert!(!engine.is_viewport_moving());
    assert!(!engine.is_layout_animating());
    assert_eq!(engine.lod(), NodeLod::Full);
    let idle_pres = engine.presentation(&store);
    assert!(!idle_pres.is_viewport_moving);
    assert!(!idle_pres.is_layout_animating);

    // Middle-button pan sets is_viewport_moving until release.
    let mid_down = PointerSample::new(
        ViewPoint::new(500.0, 320.0),
        PointerButton::Middle,
        ModifiersState::default(),
        VIEWPORT,
        0.1,
        0,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(mid_down),
        input_context(),
    );
    assert!(engine.is_viewport_moving());
    assert!(engine.presentation(&store).is_viewport_moving);

    let mid_move = PointerSample::new(
        ViewPoint::new(580.0, 350.0),
        PointerButton::Middle,
        ModifiersState::default(),
        VIEWPORT,
        0.12,
        0,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(mid_move),
        input_context(),
    );
    assert!(engine.is_viewport_moving());

    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(mid_move),
        input_context(),
    );
    assert!(!engine.is_viewport_moving());
    assert!(!engine.presentation(&store).is_viewport_moving);

    // Smooth camera animation reports is_viewport_moving until completion, and lod() tracks zoom.
    let target = ViewportTransform::new(CanvasPoint::default(), 0.45).unwrap();
    let _ = engine.animate_viewport_to(target, ViewportTransition::FAST);
    assert!(engine.is_viewport_moving());
    assert!(engine.presentation(&store).is_viewport_moving);
    for _ in 0..32 {
        if !engine.needs_tick() {
            break;
        }
        engine.dispatch(
            &mut store,
            CanvasInput::Tick { dt_secs: 0.03 },
            input_context(),
        );
    }
    assert!(!engine.is_viewport_moving());
    assert_eq!(engine.lod(), NodeLod::Compact);

    let _ = engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.2).unwrap());
    assert_eq!(engine.lod(), NodeLod::Overview);

    // Layout animation reports is_layout_animating and emits LayoutAnimationSettled exactly once.
    let before = engine.capture_layout_snapshot(&store);
    let _ = engine.command(
        &mut store,
        vec![GraphChange::MoveNodes(vec![(
            a,
            CanvasPoint::new(360.0, 220.0),
        )])],
    );
    engine.sync(&store);
    assert!(engine.animate_layout_from(&before, &store));
    assert!(engine.is_layout_animating());
    assert!(engine.presentation(&store).is_layout_animating);

    let mut settled_count = 0usize;
    for _ in 0..48 {
        if !engine.needs_tick() {
            break;
        }
        let effects = engine.dispatch(
            &mut store,
            CanvasInput::Tick { dt_secs: 0.025 },
            input_context(),
        );
        settled_count += effects
            .events
            .iter()
            .filter(|event| matches!(event, CanvasEvent::LayoutAnimationSettled))
            .count();
    }
    assert_eq!(settled_count, 1);
    assert!(!engine.is_layout_animating());
    assert!(!engine.presentation(&store).is_layout_animating);
    assert!(!engine.needs_tick());

    // Extra idle tick must not re-emit LayoutAnimationSettled.
    let idle_tick = engine.dispatch(
        &mut store,
        CanvasInput::Tick { dt_secs: 0.025 },
        input_context(),
    );
    assert!(
        !idle_tick
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::LayoutAnimationSettled))
    );
}

#[test]
fn incremental_branch_projection_matches_full_rebuild_and_folds_only_read_incident_edges() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 500., 100.));
    let left = graph.add_node(card(2, 200., 200.).with_branch_parent(root, 1));
    let right = graph.add_node(card(3, 800., 200.).with_branch_parent(root, 2));
    let leaf = graph.add_node(card(4, 100., 200.).with_branch_parent(left, 1));
    graph.add_edge(Edge::between_nodes(leaf, right));
    for i in 5..1010 {
        let child =
            graph.add_node(card(i, 1000., i as f32 * 50.).with_branch_parent(right, i as i64));
        graph.add_edge(Edge::between_nodes(right, child));
    }
    let mut view = CanvasView::new();
    view.set_structural_connectors(jellyflow::StructuralConnectorMode::derived(
        EdgeRoute::fork_spine(),
    ));
    graph.nodes.get_mut(&root).unwrap().branch_layout =
        Some(jellyflow::BranchLayoutMode::Bilateral);
    let mut store = GraphStore::new(graph);
    view.sync_graph(&store);
    view.set_view_layout_overrides(
        root,
        [(leaf, CanvasPoint::new(150., 220.))].into_iter().collect(),
    );
    for collapsed in [true, false] {
        let observed = ObservedSource::new(&store);
        assert!(view.set_view_collapsed(&observed, left, Some(collapsed)));
        assert_eq!(observed.edge_scans.get(), 0);
        assert_eq!(observed.edge_reads.get(), 1);
        let before = view.save_state();
        assert_delta_parity(&mut view, &store, before, &GraphDelta::default());
    }
    let extra = NodeId::from_u64(2000);
    for step in 0..6 {
        let before = view.save_state();
        let outcome = store
            .try_transaction_receipt::<jellyflow::StoreError>(|tx| {
                match step {
                    0 => {
                        tx.add_node_with_ports(
                            card(2000, 50., 220.).with_branch_parent(leaf, 1),
                            [],
                        )?;
                    }
                    1 => {
                        tx.reparent_branch(leaf, Some(right), 0, None)?;
                    }
                    2 => {
                        tx.reparent_branch(right, Some(root), 2, Some(BranchSide::Left))?;
                    }
                    3 | 4 => {
                        tx.set_collapsed(leaf, step == 3)?;
                    }
                    _ => {
                        tx.apply_changes(&[GraphChange::Delete {
                            nodes: vec![extra],
                            edges: vec![],
                        }])?;
                    }
                }
                Ok(())
            })
            .unwrap();
        let receipt = applied(outcome);
        let observed = ObservedSource::new(&store);
        view.sync_delta(&observed, &receipt.delta);
        assert_eq!(observed.edge_scans.get(), 0, "step {step}");
        assert!(observed.edge_reads.get() <= 1);
        assert_delta_parity(&mut view, &store, before, &GraphDelta::default());
        assert_eq!(
            view.view_resting_pos(leaf),
            Some(CanvasPoint::new(150., 220.))
        );
    }
}

#[test]
fn incremental_cycle_fallback_and_raw_incidence_follow_hidden_reconnected_edges() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100., 100.));
    let b = graph.add_node(card(2, 300., 100.).with_branch_parent(a, 0));
    let c = graph.add_node(card(3, 500., 100.));
    let d = graph.add_node(card(4, 700., 100.).with_branch_parent(c, 0));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut view = CanvasView::new();
    view.set_structural_connectors(CanvasProfile::mindmap_derived().scene.structural_connectors);
    view.sync_graph(&graph);
    view.refresh_routes(&graph);
    for parent in [Some(b), None] {
        let before = view.save_state();
        graph.nodes.get_mut(&a).unwrap().pos.y += 70.;
        graph.nodes.get_mut(&a).unwrap().branch_parent = parent;
        let mut delta = GraphDelta::default();
        delta.hierarchy_changed = true;
        delta.dirty_nodes = vec![a, b];
        assert_delta_parity(&mut view, &graph, before, &delta);
    }
    let row = graph.edges.get_mut(&edge).unwrap();
    row.target = d;
    row.hidden = true;
    let before = view.save_state();
    let mut delta = GraphDelta::default();
    delta.dirty_edges.push(edge);
    assert_delta_parity(&mut view, &graph, before, &delta);
    let observed = ObservedSource::new(&graph);
    view.toggle_view_collapsed(&observed, a);
    assert_eq!(observed.edge_reads.get(), 0);
    view.toggle_view_collapsed(&observed, c);
    assert_eq!(observed.edge_reads.get(), 1);
    assert_eq!(observed.edge_scans.get(), 0);
    graph.remove_edge(edge);
    let before = view.save_state();
    let mut delta = GraphDelta::default();
    delta.removed_edges.push(edge);
    assert_delta_parity(&mut view, &graph, before, &delta);
    let observed = ObservedSource::new(&graph);
    view.toggle_view_collapsed(&observed, c);
    assert_eq!(observed.edge_reads.get(), 0);
}

#[test]
fn bulk_reorder_and_container_changes_match_a_full_projection() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100., 100.).with_is_container(true));
    let b = graph.add_node(card(2, 600., 100.).with_is_container(true));
    for i in 0..1024 {
        graph.add_node(
            card(3 + i, 300., 50. * i as f32)
                .with_branch_parent(a, i as i64)
                .with_container(a),
        );
    }
    let mut view = CanvasView::new();
    view.set_structural_connectors(CanvasProfile::mindmap_derived().scene.structural_connectors);
    view.sync_graph(&graph);
    let mut indexed_view = view.clone();
    let mut delta = GraphDelta::default();
    delta.hierarchy_changed = true;
    for i in 0..1024 {
        if i % 5 == 0 {
            continue;
        }
        let id = NodeId::from_u64(3 + i);
        let node = graph.nodes.get_mut(&id).unwrap();
        node.sibling_order = 1024 - i as i64;
        if i % 2 == 0 {
            node.branch_parent = Some(b);
        }
        if i % 3 == 0 {
            node.container = Some(b);
        }
        delta.dirty_nodes.push(id);
    }
    let before = view.save_state();
    assert_delta_parity(&mut view, &graph, before, &delta);
    let store = GraphStore::new(graph);
    let before = indexed_view.save_state();
    assert_delta_parity(&mut indexed_view, &store, before, &delta);
}
