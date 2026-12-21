use jellyflow::GraphCommandTarget as _;
use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, CanvasRect,
    CanvasSize, CanvasView, Edge, EdgeEndpointPosition, EdgeHitTestOptions, EdgePosition,
    EdgeRoute, FramePlan, Graph, GraphDelta, GraphId, GraphPolicy, GraphSource, GraphStore,
    HandlePosition, HitTarget, KeySample, LogicalKey, ModifiersState, Node, NodeId, PathCommand,
    PointerCaptureEffect, ToolMode, ViewPoint, ViewRect, ViewSize, ViewState, ViewportTransform,
    edge_path_distance, resolve_edge_path, resolve_edge_path_ex,
};

use super::support::{
    VIEWPORT, applied, card, drag_move, frame, input_context, key, pointer, release, select_nodes,
    start_drag,
};

use jellyflow::{CursorHint, FrameHits, HullOptions, PasteOutcome, TextDragPolicy};

const AT: ViewPoint = ViewPoint::new(180., 120.);

fn fixture() -> (CanvasEngine, GraphStore, NodeId, NodeId) {
    let mut graph: Graph = Graph::new();
    let owner = graph.add_node(card(1, 100., 100.));
    let other = graph.add_node(card(2, 400., 100.));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    (engine, store, owner, other)
}

fn adornment(engine: &mut CanvasEngine, store: &impl GraphSource, owner: NodeId) -> FramePlan {
    let mut plan = frame(engine, store, VIEWPORT);
    let mut hits = FrameHits::default();
    hits.push_adornment(
        owner,
        42,
        ViewRect::new(ViewPoint::new(170., 110.), ViewSize::new(20., 20.)),
    );
    assert!(engine.publish_frame_hits(&mut plan, hits));
    plan
}

fn clicked(effects: CanvasEffects) -> bool {
    effects
        .events
        .iter()
        .any(|event| matches!(event, CanvasEvent::NodeAdornmentClicked { slot: 42, .. }))
}

#[test]
fn removing_pressed_adornment_during_preview_invalidates_publication() {
    let (mut engine, mut store, owner, other) = fixture();
    assert!(
        engine.set_drag_preview_overrides(
            [(other, CanvasPoint::new(500., 200.))]
                .into_iter()
                .collect(),
            false
        )
    );
    adornment(&mut engine, &store, owner);
    start_drag(&mut engine, &mut store, AT);
    let mut next = frame(&mut engine, &store, VIEWPORT);
    assert!(!engine.publish_frame_hits(&mut next, FrameHits::default()));
    assert!(engine.captured_button().is_none());
    assert!(!clicked(release(&mut engine, &mut store, AT)));
}

#[test]
fn adornment_click_survives_editor_close_or_unrelated_motion() {
    for editing in [true, false] {
        let (mut engine, mut store, owner, other) = fixture();
        if editing {
            engine.set_editing_node(Some(other));
        } else {
            assert!(
                engine.animate_layout_from(
                    &[(other, CanvasPoint::new(350., 100.))]
                        .into_iter()
                        .collect::<rustc_hash::FxHashMap<_, _>>(),
                    &store
                )
            );
        }
        adornment(&mut engine, &store, owner);
        start_drag(&mut engine, &mut store, AT);
        assert!(engine.editing_node().is_none());
        assert!(clicked(release(&mut engine, &mut store, AT)));
    }
}

#[test]
fn explicit_canvas_tools_take_priority_over_adornments() {
    for tool in [
        ToolMode::Hand,
        ToolMode::Lasso,
        ToolMode::Cut,
        ToolMode::Select,
    ] {
        let (mut engine, mut store, owner, _) = fixture();
        engine.set_tool_mode(tool);
        if tool == ToolMode::Select {
            key(
                &mut engine,
                &mut store,
                LogicalKey::Space,
                ModifiersState::default(),
            );
        }
        adornment(&mut engine, &store, owner);
        start_drag(&mut engine, &mut store, AT);
        assert!(!clicked(release(&mut engine, &mut store, AT)), "{tool:?}");
    }
}

#[test]
fn stale_mount_preserves_newer_hits_and_publication_rights() {
    let (mut engine, store, owner, _) = fixture();
    let old = engine.begin_frame(&store, VIEWPORT);
    let mut latest = adornment(&mut engine, &store, owner);
    let mut stale = engine.finish_frame(&store, old, []);
    assert!(!engine.publish_frame_hits(&mut stale, FrameHits::default()));
    assert_eq!(
        engine.hit_plan().unwrap().pick(engine.view(), &store, AT),
        HitTarget::NodeAdornment(owner, 42)
    );
    assert!(engine.publish_frame_hits(&mut latest, FrameHits::default()));
}

#[test]
fn policy_and_unversioned_sync_expire_native_regions() {
    let (mut engine, mut store, owner, _) = fixture();
    let mut plan = adornment(&mut engine, &store, owner);
    store.set_policy(GraphPolicy::read_only());
    engine.sync(&store);
    assert!(!engine.publish_frame_hits(&mut plan, FrameHits::default()));
    let raw = store.graph();
    let mut plan = adornment(&mut engine, raw, owner);
    engine.sync(raw);
    assert!(!engine.publish_frame_hits(&mut plan, FrameHits::default()));
}

#[test]
fn custom_paste_resyncs_existing_nodes_and_releases_capture() {
    let (mut engine, mut store, owner, other) = fixture();
    let destination = CanvasPoint::new(550., 320.);
    start_drag(&mut engine, &mut store, ViewPoint::new(140., 120.));
    let effects = engine.handle_paste(&mut store, None, false, |target, _| {
        target.move_nodes([(other, destination)]).unwrap();
        target.duplicate_selection_outcome(&[owner], CanvasPoint::new(40., 40.))
    });
    assert!(applied(effects.apply_outcome.unwrap()).full_resync);
    assert_eq!(effects.capture, PointerCaptureEffect::Release);
    assert_eq!(
        engine.view().node_rect(&store, other).unwrap().origin,
        destination
    );
    assert_eq!(engine.view().selection().nodes.len(), 1);
    assert!(
        engine.animate_layout_from(
            &[(owner, destination)]
                .into_iter()
                .collect::<rustc_hash::FxHashMap<_, _>>(),
            &store
        )
    );
    engine.set_editing_node(Some(other));
    let effects = engine.handle_paste(&mut store, None, false, |_, _| panic!());
    assert!(effects.needs_tick && !effects.consumed);
}

#[test]
fn text_escape_precedes_graph_deselection_and_camera_motion_expires_text_cursor() {
    let (mut engine, mut store, owner, _) = fixture();
    let mut profile = *engine.profile();
    profile.text = TextDragPolicy::SelectText;
    engine.set_profile(profile);
    select_nodes(&mut engine, &store, [owner]);
    let mut ctx = input_context();
    ctx.has_text_selection = true;
    ctx.over_selectable_text = true;
    let escape = CanvasInput::Key(KeySample::new(
        LogicalKey::Escape,
        ModifiersState::default(),
    ));
    let effects = engine.dispatch(&mut store, escape, ctx);
    assert!(effects.consumed && effects.redraw && effects.clear_text_selection);
    assert!(engine.view().selection().nodes.contains(&owner));
    let select_all = CanvasInput::Key(KeySample::new(
        LogicalKey::Char('a'),
        ModifiersState::new(false, false, true, false, true),
    ));
    assert!(
        engine
            .dispatch(&mut store, select_all, ctx)
            .clear_text_selection
    );
    let hover = CanvasInput::PointerMove(pointer(ViewPoint::new(140., 120.)));
    assert_eq!(
        engine.dispatch(&mut store, hover, ctx).cursor,
        CursorHint::Text
    );
    engine.set_viewport(ViewportTransform::new(CanvasPoint::new(800., 0.), 1.).unwrap());
    let effects = engine.handle_paste(&mut store, None, false, |_, _| PasteOutcome::Unhandled);
    assert_ne!(effects.cursor, CursorHint::Text);
}

#[test]
fn hull_header_and_cached_bounds_follow_members() {
    let mut graph: Graph = Graph::new();
    let authored = CanvasRect::new(CanvasPoint::new(900., 500.), CanvasSize::new(200., 180.));
    let owner = graph.add_node(Node::container_frame("frame", authored, ()));
    graph.add_node(card(1, 200., 200.).with_container(owner));
    let mut store = GraphStore::new(graph);
    let options = HullOptions::new(50., 8.);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let original = view.ensure_content_bounds_cached();
    assert!(view.set_container_hull(owner, Some(options)));
    let expected = view.container_hull(owner).unwrap().bounds();
    assert_eq!(view.ensure_content_bounds_cached(), Some(expected));
    assert!(view.set_container_hull(owner, None));
    assert_eq!(view.ensure_content_bounds_cached(), original);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    engine.sync(&store);
    engine.set_container_hull(owner, Some(options));
    let at = ViewPoint::new(240., expected.top() + 5.);
    let effects = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(at)),
        input_context(),
    );
    assert_eq!(effects.cursor, CursorHint::Pointer);
    start_drag(&mut engine, &mut store, at);
    drag_move(&mut engine, &mut store, ViewPoint::new(at.x + 70., at.y));
    assert!(engine.presentation(&store).dragging_nodes.contains(&owner));
}

#[test]
fn duplicate_delta_leaf_fold_and_foreign_camera_are_noops() {
    let (_, store, owner, _) = fixture();
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let original = view.draw_order().to_vec();
    let mut delta = GraphDelta::default();
    delta.added_nodes = vec![owner, owner];
    view.sync_delta(&store, &delta);
    assert_eq!(view.draw_order(), original);
    assert!(!view.toggle_view_collapsed(&store, owner));
    assert!(view.save_state().fold_overrides.is_empty());
    let camera = ViewportTransform::new(CanvasPoint::new(200., 100.), 1.5).unwrap();
    view.set_viewport(camera);
    let state = ViewState {
        source_id: Some(GraphId::from_u64(111)),
        ..ViewState::default()
    };
    view.restore_state(state, &store);
    assert_eq!(view.viewport(), camera);
}

#[test]
fn long_routes_keep_every_corner_and_huge_arcs_remain_pickable() {
    use jellyflow::{EdgeFlattenOptions, flatten_edge_path};
    let endpoints = |a, b| EdgePosition {
        source: EdgeEndpointPosition {
            point: CanvasPoint::new(a, 0.),
            position: HandlePosition::Right,
        },
        target: EdgeEndpointPosition {
            point: CanvasPoint::new(b, 0.),
            position: HandlePosition::Left,
        },
    };
    let bends: Vec<_> = (1..=600)
        .map(|i| CanvasPoint::new(i as f32 * 20., (i % 2) as f32 * 40.))
        .collect();
    let path =
        resolve_edge_path_ex(EdgeRoute::smooth_step(), endpoints(0., 12020.), &bends, 0.).unwrap();
    assert!(
        path.commands
            .iter()
            .filter(|c| matches!(c, PathCommand::CubicTo { .. }))
            .count()
            > 256
    );
    let flat = flatten_edge_path(&path, EdgeFlattenOptions::default()).unwrap();
    assert!(flat.segments.len() >= bends.len());
    let huge = endpoints(-1e30, 1e30);
    let arc = resolve_edge_path_ex(EdgeRoute::arc(0.25), huge, &[], f32::NAN).unwrap();
    assert_eq!(arc, resolve_edge_path(EdgeRoute::arc(0.25), huge).unwrap());
    assert_eq!(
        edge_path_distance(&arc, huge.source.point, EdgeHitTestOptions::default()).unwrap(),
        Some(0.)
    );
}

#[test]
fn long_knockouts_and_duplicate_vertices_keep_screen_and_dash_boundaries() {
    use jellyflow::knockout_polyline_spans;
    let p = |x| ViewPoint::new(x, 0.);
    let cut = ViewRect::new(ViewPoint::new(-2., -1.), ViewSize::new(4., 2.));
    let spans = knockout_polyline_spans(&[p(-1e9), p(1e9)], &[0., 2e9], &[cut]);
    assert_eq!(spans.len(), 2);
    assert!((spans[0].0[1].x + 2.).abs() < 0.001);
    assert!((spans[1].0[0].x - 2.).abs() < 0.001);
    let spans = knockout_polyline_spans(&[p(1.), p(2.), p(2.), p(3.)], &[0., 1., 7., 8.], &[]);
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[1].1, [7., 8.]);
    let far = CanvasRect::new(CanvasPoint::new(-1e12, 0.), CanvasSize::new(1., 1.));
    let near = CanvasRect::new(CanvasPoint::new(12., 1.), CanvasSize::new(120., 5.));
    assert!(
        far.union(near)
            .unwrap()
            .contains_point(CanvasPoint::new(132., 6.))
    );
}

#[test]
fn zero_arc_and_straight_get_distinct_parallel_channels() {
    let mut graph: Graph = Graph::new();
    let [a, b] = [1, 2].map(|i| graph.add_node(card(i, 200. * i as f32, 100.)));
    for route in [EdgeRoute::Straight, EdgeRoute::arc(0.)] {
        graph.add_edge(
            Edge::between_nodes(a, b)
                .with_label("label")
                .with_route(route),
        );
    }
    let plan = frame(&mut CanvasEngine::default(), &graph, VIEWPORT);
    assert_ne!(
        plan.edge_labels[0].canvas_pos,
        plan.edge_labels[1].canvas_pos
    );
}
