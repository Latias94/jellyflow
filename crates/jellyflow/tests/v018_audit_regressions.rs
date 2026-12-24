//! Regression tests for every verified P0, P1, and P2 v0.18 audit fix inside `crates/jellyflow`.

use jellyflow::paint::{
    CanvasChromeStyle, ConnectHandleGlyph, ConnectHandleVisualStyle, EdgeLabelPass,
    EdgeLabelPassScratch, InteractionOverlayScene, OverlayLayer, OverlayPrimitive,
    build_interaction_overlay_primitives,
};
use jellyflow::*;

#[path = "v018_audit_regressions/projection.rs"]
mod projection;

const VIEWPORT: ViewSize = ViewSize::new(900.0, 640.0);

fn card(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(w, h))
}

fn container(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node::container_frame(
        "container",
        CanvasRect::new(CanvasPoint::new(x, y), CanvasSize::new(w, h)),
        (),
    )
}

fn pointer(x: f32, y: f32) -> PointerSample {
    PointerSample::new(
        ViewPoint::new(x, y),
        PointerButton::Left,
        ModifiersState::default(),
        VIEWPORT,
        1.0,
        1,
    )
}

fn frame<S: GraphSource + ?Sized>(engine: &mut CanvasEngine, source: &S) -> FramePlan {
    let mount = engine.begin_frame(source, VIEWPORT);
    engine.finish_frame(source, mount, [])
}

fn focused_ctx() -> InputContext {
    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    ctx
}

fn applied(outcome: ApplyOutcome) -> ChangeReceipt {
    match outcome {
        ApplyOutcome::Applied(r) => r,
        other => panic!("expected Applied receipt, got {other:?}"),
    }
}

// #1: HostShortcut::Cut preserves ViewportTimerAction::Schedule (finish_effects runs once).
#[test]
fn host_shortcut_cut_preserves_viewport_timer_action() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    engine.set_viewport_settle_delay_secs(0.25);
    frame(&mut engine, &store);
    engine.select_node(&store, Some(a));
    // Trigger a pending viewport settle timer schedule via viewport resize.
    engine.set_viewport_size(ViewSize::new(940.0, 640.0));
    let cut = engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(
            LogicalKey::Char('x'),
            ModifiersState::new(false, false, true, false, true),
        )),
        focused_ctx(),
    );
    assert!(cut.consumed);
    assert_eq!(store.node_count(), 0);
    assert!(
        matches!(cut.viewport_timer, ViewportTimerAction::Schedule(_)),
        "expected Schedule to survive HostShortcut::Cut, got {:?}",
        cut.viewport_timer
    );
}

// #2: replace_resting(None, _) clears container_rect_overrides across clear, focus-root, and undo.
#[test]
fn replace_resting_none_clears_container_rect_overrides_on_clear_focus_and_undo() {
    let mut g: Graph = Graph::new();
    let c = g.add_node(container(50.0, 50.0, 200.0, 160.0));
    let child = card(80.0, 80.0, 80.0, 50.0).with_container(c);
    let _child_id = g.add_node(child);
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    let orig_rect = engine.view().node_rect(&store, c).unwrap();
    let override_rect = CanvasRect::new(
        CanvasPoint::new(300.0, 250.0),
        CanvasSize::new(400.0, 300.0),
    );

    // (a) clear_view_layout_overrides(None, false)
    assert!(engine.set_view_container_rect_overrides([(c, override_rect)]));
    assert_eq!(engine.view().node_rect(&store, c), Some(override_rect));
    assert!(engine.clear_view_layout_overrides(None, false));
    assert!(engine.view().view_container_rect_overrides().is_empty());
    assert_eq!(engine.view().node_rect(&store, c), Some(orig_rect));

    // (b) set_focus_root change clears container_rect_overrides via replace_resting(None, _)
    assert!(engine.set_view_container_rect_overrides([(c, override_rect)]));
    engine.set_focus_root(&store, Some(c));
    assert!(engine.view().view_container_rect_overrides().is_empty());
    assert_eq!(engine.view().node_rect(&store, c), Some(orig_rect));
    engine.set_focus_root(&store, None);

    // (c) undo clears container_rect_overrides via replace_resting(None, _)
    engine.command(
        &mut store,
        vec![GraphChange::MoveNodes(vec![(
            c,
            CanvasPoint::new(60.0, 60.0),
        )])],
    );
    assert!(engine.set_view_container_rect_overrides([(c, override_rect)]));
    assert_eq!(engine.view().node_rect(&store, c), Some(override_rect));
    engine.undo(&mut store);
    assert!(engine.view().view_container_rect_overrides().is_empty());
    assert_eq!(engine.view().node_rect(&store, c), Some(orig_rect));
}

// #3: Scope-layered projected state in CanvasView/CanvasEngine (hulls, routes, clone, doc switch).
#[test]
fn projected_scope_patch_isolation_hulls_routes_clone_and_document_switch() {
    let mut g: Graph = Graph::new();
    let host_c = g.add_node(container(10.0, 10.0, 180.0, 120.0));
    let hc = g.add_node(card(30.0, 50.0, 80.0, 40.0).with_container(host_c));

    let proj_c = g.add_node(container(300.0, 100.0, 260.0, 200.0));
    let pc = g.add_node(card(340.0, 180.0, 80.0, 40.0).with_container(proj_c));

    let s1 = g.add_node(card(0.0, 400.0, 60.0, 40.0));
    let s2 = g.add_node(card(100.0, 400.0, 60.0, 40.0));
    let (scope_a, scope_b) = if s1 < s2 { (s1, s2) } else { (s2, s1) };
    let target_b = g.add_node(card(220.0, 400.0, 60.0, 40.0));
    assert!(scope_a < scope_b);

    let e_ext = g.add_edge(Edge::between_nodes(host_c, hc));
    let e_a = g.add_edge(Edge::between_nodes(scope_a, pc));
    let e_b = g.add_edge(Edge::between_nodes(scope_b, target_b));

    let store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    // Host persisted hull + external derived route.
    let host_hull = HullOptions::new(14.0, 10.0);
    assert!(engine.set_container_hull(host_c, Some(host_hull)));
    let ext_route = DerivedEdgeRoute::new(
        e_ext,
        vec![
            CanvasPoint::new(190.0, 70.0),
            CanvasPoint::new(300.0, 200.0),
        ],
    );
    assert!(engine.set_derived_edge_routes(&store, [ext_route]));

    // Asymmetric container frame: taller header above child (80px above vs 20px left/right/bottom).
    let rect_a = CanvasRect::new(
        CanvasPoint::new(310.0, 100.0),
        CanvasSize::new(220.0, 180.0),
    );
    let rect_b = CanvasRect::new(
        CanvasPoint::new(320.0, 100.0),
        CanvasSize::new(240.0, 200.0),
    );
    let route_a = DerivedEdgeRoute::new(
        e_a,
        vec![
            CanvasPoint::new(60.0, 420.0),
            CanvasPoint::new(340.0, 200.0),
        ],
    );
    let route_b = DerivedEdgeRoute::new(
        e_b,
        vec![
            CanvasPoint::new(160.0, 420.0),
            CanvasPoint::new(220.0, 420.0),
        ],
    );

    let fx_a = engine.apply_projected_scope_patch(
        &store,
        scope_a,
        [(pc, CanvasPoint::new(340.0, 200.0))],
        [(proj_c, rect_a)],
        [route_a],
        true,
        false,
    );
    assert!(fx_a.redraw);
    assert_eq!(fx_a.wake, Some(engine.wake_demand()));

    // Scope B (greater root) overrides shared proj_c rect.
    let fx_b = engine.apply_projected_scope_patch(
        &store,
        scope_b,
        [],
        [(proj_c, rect_b)],
        [route_b],
        true,
        false,
    );
    assert!(fx_b.redraw);
    assert_eq!(engine.view().node_rect(&store, proj_c), Some(rect_b));

    // Persisted save_view_state() never leaks synthetic projected hulls; host hull remains intact.
    let saved = engine.save_view_state();
    assert_eq!(saved.container_hulls.get(&host_c), Some(&host_hull));
    assert!(!saved.container_hulls.contains_key(&proj_c));

    // Projected hull exists under ProjectedView and does NOT shrink asymmetric header top.
    assert!(engine.view().container_hull(proj_c).is_some());
    let bounds = engine.view().node_rect(&store, proj_c).unwrap();
    assert!(bounds.top() <= rect_b.top() + 0.01);

    // Switching policy to PersistentDocument hides projected hull while preserving host hull.
    let mut freeform = profile;
    freeform.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::PersistentDocument;
    engine.set_profile(freeform);
    assert!(engine.view().container_hull(proj_c).is_none());
    assert!(engine.view().container_hull(host_c).is_some());
    engine.set_profile(profile);
    assert!(engine.view().container_hull(proj_c).is_some());

    // Clone engine cleanly isolates projected scopes.
    let mut cloned = engine.clone();
    cloned.clear_projected_scope(&store, scope_b, false);
    assert_eq!(cloned.view().node_rect(&store, proj_c), Some(rect_a));
    assert_eq!(engine.view().node_rect(&store, proj_c), Some(rect_b));

    // Clearing scope A preserves scope B AND preserves external derived route `e_ext`.
    engine.clear_projected_scope(&store, scope_a, false);
    assert!(!engine.has_active_derived_route(e_a));
    assert!(engine.has_active_derived_route(e_b));
    assert!(engine.has_active_derived_route(e_ext));

    // Clearing scope B removes scope B's route and hull while STILL preserving `e_ext` and `host_c` hull.
    engine.clear_projected_scope(&store, scope_b, false);
    assert!(!engine.has_active_derived_route(e_b));
    assert!(engine.has_active_derived_route(e_ext));
    assert!(engine.view().container_hull(proj_c).is_none());
    assert!(engine.view().container_hull(host_c).is_some());

    // Document switch resets projected scopes cleanly.
    engine.apply_projected_scope_patch(&store, scope_a, [], [(proj_c, rect_a)], [], true, false);
    assert!(engine.view().container_hull(proj_c).is_some());
    let other_store: GraphStore = GraphStore::new(Graph::new());
    engine.sync(&other_store);
    assert!(engine.view().view_container_rect_overrides().is_empty());
    assert!(engine.view().container_hull(proj_c).is_none());
}

// #4: awaiting_drop_label_publish clears on occlusion / occluded ExternalDragInput::Move and does not latch.
#[test]
fn awaiting_drop_label_publish_clears_on_occlusion_and_does_not_latch() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 200.0, 100.0, 60.0));
    let b = g.add_node(card(450.0, 200.0, 100.0, 60.0));
    let _e = g.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let _f = frame(&mut engine, &store);

    let mid = pointer(325.0, 230.0);
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "tag".into(),
            sample: mid,
        }),
        InputContext::default(),
    );
    let f1 = frame(&mut engine, &store);
    assert!(f1.presentation.drop_preview.is_some());

    // Occlude the drop point -> clears active drop AND clears awaiting_drop_label_publish latch.
    let occ = ViewRect::new(ViewPoint::new(280.0, 190.0), ViewSize::new(100.0, 80.0));
    assert!(engine.set_occluders(&[occ]));
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Move(mid)),
        InputContext::default(),
    );
    let mut f2 = frame(&mut engine, &store);
    assert!(f2.presentation.drop_preview.is_none());
    let mut hits = engine.take_frame_hits_scratch();
    hits.clear();
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f2, &mut hits),
        PublishHitsOutcome::Published
    );
    // Publishing empty hits after occlusion must NOT trigger a latched extra redraw.
    assert!(!engine.wake_demand().redraw);
}

// #5: HitGeometry::adornment_owner allows layout-animating nodes and rejects actively resizing nodes.
#[test]
fn adornment_owner_allows_layout_animating_nodes_and_rejects_resizing_nodes() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 120.0, 80.0));
    let b = g.add_node(card(320.0, 100.0, 120.0, 80.0));
    let mut store = GraphStore::new(g).with_policy(GraphPolicy::default().with_resizable(true));
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);

    // Layout-animate node `a` so `presentation.node_visual_overrides` contains `a`.
    let snap = engine.capture_layout_snapshot(&store);
    engine.command(
        &mut store,
        vec![GraphChange::MoveNodes(vec![(
            a,
            CanvasPoint::new(180.0, 100.0),
        )])],
    );
    assert!(engine.animate_layout_from(&snap, &store));
    let mut anim_frame = frame(&mut engine, &store);
    assert!(
        anim_frame
            .presentation
            .node_visual_overrides
            .contains_key(&a)
    );
    let a_rect = anim_frame
        .foreground_nodes
        .iter()
        .find(|n| n.id == a)
        .unwrap()
        .screen_rect();
    let badge = ViewRect::new(a_rect.origin, ViewSize::new(24.0, 24.0));
    let mut hits = engine.take_frame_hits_scratch();
    hits.clear();
    hits.push_adornment(a, 7, badge);
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut anim_frame, &mut hits),
        PublishHitsOutcome::Published
    );
    let center = badge.center().unwrap();
    let down = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(center.x, center.y)),
        InputContext::default(),
    );
    assert!(down.consumed);
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(center.x, center.y)),
        InputContext::default(),
    );
    assert!(
        up.events.iter().any(
            |ev| matches!(ev, CanvasEvent::NodeAdornmentClicked { node, slot: 7 } if *node == a)
        ),
        "layout-animating node must still receive NodeAdornmentClicked, events={:?}",
        up.events
    );

    // Finish animation, then start actively resizing `b` -> adornments on `b` are rejected.
    for _ in 0..80 {
        if !engine.needs_tick() {
            break;
        }
        engine.tick(&store, 0.016);
    }
    engine.select_node(&store, Some(b));
    let sel_frame = frame(&mut engine, &store);
    let handle = sel_frame.resize_handles()[0];
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(handle.screen_pos.x, handle.screen_pos.y)),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(
            handle.screen_pos.x + 20.0,
            handle.screen_pos.y + 10.0,
        )),
        InputContext::default(),
    );
    let mut resize_frame = frame(&mut engine, &store);
    assert_eq!(
        resize_frame.presentation.resizing_node.map(|r| r.node),
        Some(b)
    );
    let b_rect = resize_frame
        .foreground_nodes
        .iter()
        .find(|n| n.id == b)
        .unwrap()
        .screen_rect();
    let b_badge = ViewRect::new(b_rect.origin, ViewSize::new(24.0, 24.0));
    hits.clear();
    hits.push_adornment(b, 9, b_badge);
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut resize_frame, &mut hits),
        PublishHitsOutcome::Published
    );
    // Adornment on actively resizing node must be culled by HitGeometry::adornment_owner.
    assert_ne!(
        resize_frame
            .hit_plan
            .pick(engine.view(), &store, b_badge.center().unwrap()),
        HitTarget::NodeAdornment(b, 9)
    );
}

// #6: Edge-label drag started while inline editor is open uses published FrameHits visual center.
#[test]
fn edge_label_drag_while_inline_editor_open_uses_published_visual_center() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(80.0, 200.0, 100.0, 60.0));
    let b = g.add_node(card(480.0, 200.0, 100.0, 60.0));
    let e = g.add_edge(Edge::between_nodes(a, b).with_label("flow"));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    // Open inline editor on node `a`, then render a frame and publish an offset visual center.
    let _ = engine.begin_edit(a);
    let mut f = frame(&mut engine, &store);

    // Publish an offset visual center (shifted vertically above the straight path y=230).
    let published = ViewRect::new(ViewPoint::new(300.0, 150.0), ViewSize::new(60.0, 24.0));
    let mut hits = engine.take_frame_hits_scratch();
    hits.clear();
    hits.push_label(e, 0, Some(published));
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f, &mut hits),
        PublishHitsOutcome::Published
    );

    // Press & drag the edge label directly while inline editor is open.
    let c = published.center().unwrap();
    let down = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(c.x, c.y)),
        focused_ctx(),
    );
    assert!(down.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::EditingNodeChanged {
            previous: Some(prev),
            current: None,
            reason: EditEndReason::ClickedOutside
        } if *prev == a
    )));
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(c.x + 20.0, c.y + 10.0)),
        focused_ctx(),
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(c.x + 20.0, c.y + 10.0)),
        focused_ctx(),
    );
    assert!(up.last_apply_outcome().is_some());
    // Resulting placement must be anchored near published.center() + (20, 10) = (350, 172),
    // NOT near the raw un-offset midpoint y=230!
    let placed_y = match store.edge(e).unwrap().label_placement {
        EdgeLabelPlacement::CanvasPoint(p) => p.y,
        EdgeLabelPlacement::AlongPath { normal_offset, .. } => 230.0 + normal_offset,
        EdgeLabelPlacement::Auto => panic!("expected dragged label placement"),
        other => panic!("unexpected placement {other:?}"),
    };
    assert!(
        (placed_y - (c.y + 10.0)).abs() < 8.0,
        "label drag jumped away from published visual center: placed_y={placed_y}, expected ~{}",
        c.y + 10.0
    );
}

// #7: Custom non-Space key bound to SpacePan(true) releases cleanly on keyup (case-insensitive) and FocusLost.
#[test]
fn custom_space_pan_key_releases_on_keyup_and_focus_loss() {
    let mut g: Graph = Graph::new();
    g.add_node(card(100.0, 100.0, 80.0, 50.0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let mut overrides = KeymapOverrides::default();
    overrides.bind(
        KeyChord::new(LogicalKey::Char('h'), ModifiersState::default()),
        KeyBinding::SpacePan(true),
    );
    engine.set_keymap_overrides(overrides);
    frame(&mut engine, &store);

    // Press lowercase 'h' -> Grab cursor active.
    let down = engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(
            LogicalKey::Char('h'),
            ModifiersState::default(),
        )),
        focused_ctx(),
    );
    assert!(down.consumed);
    assert_eq!(down.cursor, Some(CursorHint::Grab));

    // Release uppercase 'H' (e.g. Shift pressed while holding pan key) -> pan releases cleanly!
    let up = engine.dispatch(
        &mut store,
        CanvasInput::Key(
            KeySample::new(
                LogicalKey::Char('H'),
                ModifiersState::new(true, false, false, false, false),
            )
            .with_pressed(false),
        ),
        focused_ctx(),
    );
    assert!(up.consumed);
    assert_eq!(up.cursor, Some(CursorHint::Default));

    // Re-activate with 'h', then lose keyboard focus -> pan releases cleanly!
    let down2 = engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(
            LogicalKey::Char('h'),
            ModifiersState::default(),
        )),
        focused_ctx(),
    );
    assert_eq!(down2.cursor, Some(CursorHint::Grab));
    let blur = engine.dispatch(&mut store, CanvasInput::FocusLost, InputContext::default());
    assert_eq!(blur.cursor, Some(CursorHint::Default));
}

// #9: ToolMode::Passthrough does not steal Space keydown or set CursorHint::Grab, still releases held Space.
#[test]
fn passthrough_tool_ignores_space_pan_keydown_and_releases_held_space() {
    let mut g: Graph = Graph::new();
    g.add_node(card(100.0, 100.0, 80.0, 50.0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);

    engine.set_tool_mode(ToolMode::Passthrough);
    let down = engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(LogicalKey::Space, ModifiersState::default())),
        focused_ctx(),
    );
    assert!(!down.consumed);
    assert_ne!(down.cursor, Some(CursorHint::Grab));

    // Hold space in Select mode, switch to Passthrough, release space -> still releases!
    engine.set_tool_mode(ToolMode::Select);
    let hold = engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(LogicalKey::Space, ModifiersState::default())),
        focused_ctx(),
    );
    assert_eq!(hold.cursor, Some(CursorHint::Grab));
    engine.set_tool_mode(ToolMode::Passthrough);
    let rel = engine.dispatch(
        &mut store,
        CanvasInput::Key(
            KeySample::new(LogicalKey::Space, ModifiersState::default()).with_pressed(false),
        ),
        focused_ctx(),
    );
    assert!(rel.consumed);
    assert_eq!(rel.cursor, Some(CursorHint::Default));
}

// #12: OverlayPrimitive::Plus carries `filled` and DirectionalArrow Line uses `opacity` with fixed width 1.5.
#[test]
fn overlay_primitive_plus_filled_and_directional_arrow_opacity_parity() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(200.0, 200.0, 120.0, 80.0));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.connection.node_connect_handle_visibility =
        NodeConnectHandleVisibility::HoveredOrSelected;
    profile.connection.small_card_retreat_extent_px = 0.0;
    let mut chrome = CanvasChromeStyle::gpui_defaults();
    chrome.connect_handle_visual_style = ConnectHandleVisualStyle::AlwaysPlus;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(a));
    let rest_frame = frame(&mut engine, &store);
    let mut scene = InteractionOverlayScene::default();
    build_interaction_overlay_primitives(&rest_frame, &chrome, &mut scene);
    let rest_pluses: Vec<_> = scene
        .layer(OverlayLayer::Handles)
        .filter_map(|p| match *p {
            OverlayPrimitive::Plus { filled, hot, .. } => Some((filled, hot)),
            _ => None,
        })
        .collect();
    assert!(!rest_pluses.is_empty());
    assert!(rest_pluses.iter().all(|&(filled, hot)| !filled && !hot));

    // Hover one connect handle -> its Plus becomes `filled == true` and `hot == true`.
    let handle = rest_frame.connect_handles()[0];
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(handle.screen_pos.x, handle.screen_pos.y)),
        InputContext::default(),
    );
    let hot_frame = frame(&mut engine, &store);
    build_interaction_overlay_primitives(&hot_frame, &chrome, &mut scene);
    assert!(scene.layer(OverlayLayer::Handles).any(|p| matches!(
        *p,
        OverlayPrimitive::Plus {
            filled: true,
            hot: true,
            ..
        }
    )));

    // DirectionalArrow hover fade: width remains 1.5 while opacity fades (< 1.0).
    let mut arrow_profile = profile;
    arrow_profile.connection.node_connect_handle_visibility =
        NodeConnectHandleVisibility::HoveredOrSelected;
    let mut arrow_chrome = CanvasChromeStyle::gpui_defaults();
    arrow_chrome.connect_handle_visual_style = ConnectHandleVisualStyle::Progressive;
    arrow_chrome.connect_handle_hover_glyph = ConnectHandleGlyph::DirectionalArrow;
    let mut arrow_engine = CanvasEngine::new(arrow_profile);
    let f0 = frame(&mut arrow_engine, &store);
    let a_center = f0.foreground_nodes[0].screen_rect().center().unwrap();
    arrow_engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(a_center.x, a_center.y)),
        InputContext::default(),
    );
    let f_mid = frame(&mut arrow_engine, &store);
    let h = f_mid.connect_handles()[0];
    // Hover the connect handle and tick a small dt so its hover_progress is strictly in (0, 1).
    arrow_engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(h.screen_pos.x, h.screen_pos.y)),
        InputContext::default(),
    );
    arrow_engine.tick(&store, 0.016);
    let f_arrow = frame(&mut arrow_engine, &store);
    build_interaction_overlay_primitives(&f_arrow, &arrow_chrome, &mut scene);
    let arrow_lines: Vec<_> = scene
        .layer(OverlayLayer::Handles)
        .filter_map(|p| match *p {
            OverlayPrimitive::Line { width, opacity, .. } => Some((width, opacity)),
            _ => None,
        })
        .collect();
    assert!(!arrow_lines.is_empty());
    assert!(
        arrow_lines
            .iter()
            .all(|&(w, op)| (w - 1.5).abs() < 1e-4 && op > 0.0 && op < 1.0),
        "expected fixed width 1.5 and faded opacity, got {arrow_lines:?}"
    );
}

// #14: resolved_cursor checks Occluder/Overlay BEFORE MiniMap.
#[test]
fn resolved_cursor_prefers_occluder_and_overlay_over_minimap() {
    let mut g: Graph = Graph::new();
    g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let panel = ViewRect::new(ViewPoint::new(600.0, 440.0), ViewSize::new(220.0, 160.0));
    engine.set_minimap_override(Some(Some(panel)), None);
    let _ = frame(&mut engine, &store);

    // Without occluder, hovering the minimap gives Grab/Pointer.
    let probe = pointer(650.0, 500.0);
    let on_map = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(probe),
        InputContext::default(),
    );
    assert_ne!(on_map.cursor, Some(CursorHint::Default));

    // Adding an occluder over the minimap forces Default cursor.
    let occ = ViewRect::new(ViewPoint::new(620.0, 470.0), ViewSize::new(80.0, 80.0));
    engine.set_occluders(&[occ]);
    let on_occ = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(probe),
        InputContext::default(),
    );
    assert_eq!(on_occ.cursor, Some(CursorHint::Default));

    // Clearing occluder and publishing an Overlay over the minimap ALSO forces Default cursor.
    engine.set_occluders(&[]);
    let mut f = frame(&mut engine, &store);
    let mut hits = engine.take_frame_hits_scratch();
    hits.clear();
    hits.push_overlay(OverlayId::new(1), occ, None);
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f, &mut hits),
        PublishHitsOutcome::Published
    );
    let on_overlay = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(probe),
        InputContext::default(),
    );
    assert_eq!(on_overlay.cursor, Some(CursorHint::Default));
}

// #15: reposition_resting updates collapsed header width (HeaderHeight) and invalidates stale port offsets.
#[test]
fn reposition_resting_updates_collapsed_header_width_and_invalidates_ports() {
    let mut g: Graph = Graph::new();
    let c = g.add_node(container(100.0, 100.0, 240.0, 160.0));
    let p = g.add_port(Port::new(c, "out", PortDirection::Out));
    let store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.scene.collapsed_container_sizing =
        CollapsedContainerSizing::HeaderHeight { height: 40.0 };
    let mut engine = CanvasEngine::new(profile);
    engine.set_view_container_collapsed_with_animation(&store, c, Some(true), false);

    // Measure port at right edge of width 240.
    let mount = engine.begin_frame(&store, VIEWPORT);
    let collapsed_h = engine.view().node_rect(&store, c).unwrap().size.height;
    let _ = engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            c,
            CanvasSize::new(240.0, collapsed_h),
            PortMeasurement::Measured(vec![MeasuredPort {
                id: p,
                rect_in_node: CanvasRect::new(
                    CanvasPoint::new(234.0, collapsed_h * 0.5 - 6.0),
                    CanvasSize::new(12.0, 12.0),
                ),
                side: HandlePosition::Right,
            }]),
        )],
    );
    let before_x = engine.view().port_anchor(&store, p).unwrap().point.x;
    assert!((before_x - 340.0).abs() < 2.0, "before_x={before_x}");

    // Resize container rect override to width 420 -> collapsed header width updates AND port re-anchors!
    let wider = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(420.0, 160.0),
    );
    assert!(engine.set_view_container_rect_overrides([(c, wider)]));
    let rect = engine.view().node_rect(&store, c).unwrap();
    assert!((rect.size.width - 420.0).abs() < 0.5);
    let after_x = engine.view().port_anchor(&store, p).unwrap().point.x;
    assert!(
        (after_x - 520.0).abs() < 2.0,
        "stale port offset was not invalidated after width change: after_x={after_x}"
    );
}

// #16: spatial_projection preserves view_container_rect_overrides and container_hulls.
#[test]
fn spatial_projection_copies_container_rect_overrides_and_hulls() {
    let mut g: Graph = Graph::new();
    let c = g.add_node(container(50.0, 50.0, 200.0, 150.0));
    g.add_node(card(80.0, 80.0, 80.0, 50.0).with_container(c));
    let store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    let custom_rect = CanvasRect::new(CanvasPoint::new(40.0, 40.0), CanvasSize::new(320.0, 240.0));
    let hull_opts = HullOptions::new(18.0, 12.0);
    assert!(engine.set_view_container_rect_overrides([(c, custom_rect)]));
    assert!(engine.set_container_hull(c, Some(hull_opts)));

    let proj = engine.spatial_projection(&store);
    assert_eq!(proj.view().node_rect(&store, c), Some(custom_rect));
    assert!(proj.view().container_hull(c).is_some());
}

// #17: resolve_splice_anchors / commit_resolved_splice_drop / SpliceNodeOntoEdge respect Loose mode,
// custom connection validator across multiple ports, and edge_deletable policy.
#[test]
fn splice_respects_loose_mode_custom_validator_and_edge_deletability() {
    // (a) Loose mode allows splicing inverted/same-direction ports and blocks Single-capacity port reuse.
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(0.0, 0.0, 80.0, 50.0));
    let b = g.add_node(card(300.0, 0.0, 80.0, 50.0));
    let m = g.add_node(card(150.0, 0.0, 80.0, 50.0));
    let a_out = g.add_port(Port::new(a, "out", PortDirection::Out));
    let b_in = g.add_port(Port::new(b, "in", PortDirection::In));
    let m_single = g
        .add_port(Port::new(m, "only_out", PortDirection::Out).with_capacity(PortCapacity::Single));
    let e = g.add_edge(Edge::with_anchors(
        a,
        EdgeAnchor::port(a_out),
        b,
        EdgeAnchor::port(b_in),
        (),
    ));
    let mut loose_store = GraphStore::new(g)
        .with_policy(GraphPolicy::default().with_connection_mode(ConnectionMode::Loose));
    // Only 1 Single-capacity port on `m`: cannot satisfy both in and out halves.
    assert_eq!(
        resolve_splice_anchors(
            &loose_store,
            e,
            m,
            SpliceAnchorPolicy::AutoCompatible,
            |_, _| true
        ),
        None
    );
    // Add a second Out port under Loose mode -> succeeds with distinct ports.
    let m_second = loose_store
        .transaction(|tx| {
            tx.add_port(
                Port::new(m, "second_out", PortDirection::Out).with_capacity(PortCapacity::Single),
            )
        })
        .unwrap();
    let resolved = resolve_splice_anchors(
        &loose_store,
        e,
        m,
        SpliceAnchorPolicy::AutoCompatible,
        |_, _| true,
    )
    .expect("Loose mode should splice using two distinct Out ports");
    assert_ne!(resolved.in_anchor, resolved.out_anchor);
    assert_eq!(resolved.in_anchor, EdgeAnchor::port(m_single.min(m_second)));
    assert_eq!(
        resolved.out_anchor,
        EdgeAnchor::port(m_single.max(m_second))
    );

    // (b) Custom validator disambiguates multiple candidate ports in commit_resolved_splice_drop.
    let mut g2: Graph = Graph::new();
    let s = g2.add_node(card(50.0, 100.0, 80.0, 50.0));
    let t = g2.add_node(card(450.0, 100.0, 80.0, 50.0));
    let mid = g2.add_node(card(250.0, 260.0, 80.0, 50.0));
    let s_out = g2.add_port(Port::new(s, "out", PortDirection::Out));
    let t_in = g2.add_port(Port::new(t, "in", PortDirection::In));
    let mid_in_bad = g2.add_port(Port::new(mid, "in1", PortDirection::In));
    let mid_in_good = g2.add_port(Port::new(mid, "in2", PortDirection::In));
    let mid_out = g2.add_port(Port::new(mid, "out", PortDirection::Out));
    let _e2 = g2.add_edge(Edge::with_anchors(
        s,
        EdgeAnchor::port(s_out),
        t,
        EdgeAnchor::port(t_in),
        (),
    ));
    let mut store2 = GraphStore::new(g2).with_connection_validator(move |_, _, to, _| {
        if to.anchor == EdgeAnchor::port(mid_in_bad) {
            Err("port 1 incompatible".into())
        } else {
            Ok(())
        }
    });
    let mut splice_profile = CanvasProfile::default();
    splice_profile.drop.edge_drop_mode = EdgeDropMode::Splice;
    let mut eng2 = CanvasEngine::new(splice_profile);
    frame(&mut eng2, &store2);
    // Drag `mid` onto the wire midpoint (290, 125) and commit via commit_resolved_splice_drop.
    eng2.dispatch(
        &mut store2,
        CanvasInput::PointerDown(pointer(290.0, 285.0)),
        InputContext::default(),
    );
    eng2.dispatch(
        &mut store2,
        CanvasInput::PointerMove(pointer(290.0, 125.0)),
        InputContext::default(),
    );
    let mut outcome = None;
    eng2.dispatch_with_handlers(
        &mut store2,
        CanvasInput::PointerUp(pointer(290.0, 125.0)),
        InputContext::default(),
        |_, _, _, _| None,
        |target, _view, request| {
            let res = commit_resolved_splice_drop(
                target,
                request,
                SpliceAnchorPolicy::AutoCompatible,
                |_, _, _| true,
            );
            outcome = Some(res.clone());
            res
        },
    );
    assert!(
        matches!(
            outcome,
            Some(DropCommitOutcome::Committed {
                semantic_completed: true,
                ..
            })
        ),
        "expected custom validator to select port 2 and commit, got {outcome:?}"
    );
    assert!(store2.graph().edges.values().any(|ed| {
        ed.source == s && ed.target == mid && ed.target_anchor == EdgeAnchor::port(mid_in_good)
    }));
    assert!(store2.graph().edges.values().any(|ed| {
        ed.source == mid && ed.source_anchor == EdgeAnchor::port(mid_out) && ed.target == t
    }));

    // (c) Non-deletable edge rejected by resolve_splice_anchors & commit_resolved_splice_drop.
    let mut g3: Graph = Graph::new();
    let n1 = g3.add_node(card(50.0, 100.0, 80.0, 50.0));
    let n2 = g3.add_node(card(450.0, 100.0, 80.0, 50.0));
    let n3 = g3.add_node(card(250.0, 260.0, 80.0, 50.0));
    let mut prot = Edge::between_nodes(n1, n2);
    prot.deletable = Some(false);
    let pe = g3.add_edge(prot);
    let mut store3 = GraphStore::new(g3);
    assert_eq!(
        resolve_splice_anchors(
            &store3,
            pe,
            n3,
            SpliceAnchorPolicy::AutoCompatible,
            |_, _| true
        ),
        None
    );
    let mut eng3 = CanvasEngine::new(splice_profile);
    frame(&mut eng3, &store3);
    eng3.dispatch(
        &mut store3,
        CanvasInput::PointerDown(pointer(290.0, 285.0)),
        InputContext::default(),
    );
    eng3.dispatch(
        &mut store3,
        CanvasInput::PointerMove(pointer(290.0, 125.0)),
        InputContext::default(),
    );
    let mut outcome3 = None;
    eng3.dispatch_with_handlers(
        &mut store3,
        CanvasInput::PointerUp(pointer(290.0, 125.0)),
        InputContext::default(),
        |_, _, _, _| None,
        |target, _view, request| {
            let res = commit_resolved_splice_drop(
                target,
                request,
                SpliceAnchorPolicy::AutoCompatible,
                |_, _, _| true,
            );
            outcome3 = Some(res.clone());
            res
        },
    );
    assert_eq!(
        outcome3,
        Some(DropCommitOutcome::Rejected(CommitError::EdgeNotDeletable(
            pe
        )))
    );
}

// #18: Local removal or hiding of hoisted focus_root emits FocusRootChanged once in dispatch and direct_command.
#[test]
fn local_removal_or_hiding_of_focus_root_emits_focus_root_changed() {
    let mut g: Graph = Graph::new();
    let c = g.add_node(container(50.0, 50.0, 200.0, 150.0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);

    // (a) Delete hoisted focus_root via direct command `delete_selection`.
    engine.set_focus_root(&store, Some(c));
    engine.select_node(&store, Some(c));
    let del_fx = engine.delete_selection(&mut store);
    assert_eq!(engine.view().focus_root(), None);
    assert_eq!(
        del_fx
            .events
            .iter()
            .filter(|ev| matches!(ev, CanvasEvent::FocusRootChanged { root: None, .. }))
            .count(),
        1
    );

    // (b) Undo restores `c`; hoist again and delete via keyboard `Delete` dispatch!
    engine.undo(&mut store);
    engine.set_focus_root(&store, Some(c));
    engine.select_node(&store, Some(c));
    let key_fx = engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(
            LogicalKey::Delete,
            ModifiersState::default(),
        )),
        focused_ctx(),
    );
    assert_eq!(engine.view().focus_root(), None);
    assert_eq!(
        key_fx
            .events
            .iter()
            .filter(|ev| matches!(ev, CanvasEvent::FocusRootChanged { root: None, .. }))
            .count(),
        1
    );

    // (c) Undo restores `c`; hoist again and hide `c` locally via sync_local_receipt -> emits FocusRootChanged once!
    engine.undo(&mut store);
    engine.set_focus_root(&store, Some(c));
    let receipt = applied(
        store
            .try_transaction_receipt(|tx| tx.set_node_hidden(c, true).map(|_| ()))
            .unwrap(),
    );
    let hide_fx = engine.sync_local_receipt(&store, &receipt, ChangeOrigin::Programmatic);
    assert_eq!(engine.view().focus_root(), None);
    assert_eq!(
        hide_fx
            .events
            .iter()
            .filter(|ev| matches!(ev, CanvasEvent::FocusRootChanged { root: None, .. }))
            .count(),
        1
    );
}

// #19: sync_local_receipt and sync_local_receipt_selecting tag local ChangeOrigin and avoid duplicate SelectionChanged.
#[test]
fn sync_local_receipt_and_selecting_avoid_remote_origin_and_duplicate_selection() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    engine.select_node(&store, Some(root));
    frame(&mut engine, &store);

    // Commit externally and sync with ChangeOrigin::Programmatic.
    let mut child = NodeId::new();
    let receipt1 = applied(
        store
            .try_transaction_receipt(|tx| {
                child =
                    tx.add_node_with_ports(card(260.0, 100.0, 100.0, 60.0), std::iter::empty())?;
                Ok::<(), StoreError>(())
            })
            .unwrap(),
    );
    let fx1 = engine.sync_local_receipt(&store, &receipt1, ChangeOrigin::Programmatic);
    assert!(fx1.redraw);
    assert!(engine.view().node_rect(&store, child).is_some());

    // Remove root + add child2 and select child2 atomically -> exactly ONE SelectionChanged with User origin!
    let mut child2 = NodeId::new();
    let receipt2 = applied(
        store
            .try_transaction_receipt(|tx| {
                child2 =
                    tx.add_node_with_ports(card(260.0, 200.0, 100.0, 60.0), std::iter::empty())?;
                tx.delete([root], []);
                Ok::<(), StoreError>(())
            })
            .unwrap(),
    );
    let fx2 =
        engine.sync_local_receipt_selecting(&store, &receipt2, ChangeOrigin::User, Some(&[child2]));
    let sel_events: Vec<_> = fx2
        .events
        .iter()
        .filter_map(|ev| match ev {
            CanvasEvent::SelectionChanged { origin, .. } => Some(*origin),
            _ => None,
        })
        .collect();
    assert_eq!(
        sel_events,
        vec![ChangeOrigin::User],
        "expected exactly 1 SelectionChanged with User origin, got {sel_events:?}"
    );
    assert!(engine.view().selection().nodes.contains(&child2));
    assert!(!engine.view().selection().nodes.contains(&child));
}

// #20: Read-only tick/tick_into preserves drag_preview_overrides and never poisons preview_slot;
// tick_with_handlers invokes on_preview and applies its returned overrides.
#[test]
fn tick_preserves_drag_preview_overrides_and_tick_with_handlers_updates_them() {
    let mut g: Graph = Graph::new();
    let _a = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let b = g.add_node(card(300.0, 350.0, 100.0, 60.0));
    let c1 = g.add_node(container(700.0, 40.0, 700.0, 260.0));
    let _c2 = g.add_node(
        container(940.0, 80.0, 300.0, 160.0)
            .with_container(c1)
            .with_z_index(1),
    );
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);

    // Scenario A: Drag `a` over `c1` via plain dispatch and install ghost-slot overrides directly.
    // Plain read-only tick & tick_into must NOT overwrite them with empty overrides or poison preview_slot!
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(130.0, 120.0)),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(780.0, 140.0)),
        InputContext::default(),
    );
    let shifted_b = CanvasPoint::new(340.0, 380.0);
    assert!(engine.set_drag_preview_overrides([(b, shifted_b)], false));
    let _ = engine.tick(&store, 0.016);
    assert_eq!(
        engine.view().drag_preview_overrides().get(&b),
        Some(&shifted_b)
    );
    let mut fx = CanvasEffects::default();
    engine.tick_into(&store, 0.016, &mut fx);
    assert_eq!(
        engine.view().drag_preview_overrides().get(&b),
        Some(&shifted_b)
    );

    // Because plain tick did NOT poison preview_slot, tick_with_handlers invokes on_preview and updates overrides!
    let shifted_b2 = CanvasPoint::new(380.0, 420.0);
    let mut preview_calls = 0usize;
    engine.tick_with_handlers(&store, 0.016, None, |_, _, _, _| {
        preview_calls += 1;
        Some(FxHashMap::from_iter([(b, shifted_b2)]))
    });
    assert_eq!(preview_calls, 1);
    assert_eq!(
        engine.view().drag_preview_overrides().get(&b),
        Some(&shifted_b2)
    );

    // Scenario B: Edge-pan via plain tick from `c1` into inner `c2`; plain tick leaves preview_slot unset
    // so the subsequent tick_with_handlers still fires on_preview for the new `c2` slot!
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(888.0, 140.0)),
        InputContext::default(),
    );
    for _ in 0..12 {
        let _ = engine.tick(&store, 0.05);
    }
    let shifted_b3 = CanvasPoint::new(410.0, 450.0);
    engine.tick_with_handlers(&store, 0.016, None, |_, _, _, _| {
        preview_calls += 1;
        Some(FxHashMap::from_iter([(b, shifted_b3)]))
    });
    assert_eq!(preview_calls, 2);
    assert_eq!(
        engine.view().drag_preview_overrides().get(&b),
        Some(&shifted_b3)
    );
}

// #21: take_pending_effects_into invalidates frame on pending_settled and reflects dirty_redraw.
#[test]
fn take_pending_effects_into_invalidates_frame_on_settled_and_sets_dirty_redraw() {
    let mut g: Graph = Graph::new();
    g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);

    // Dirty redraw without pending events -> take_pending_effects_into sets out.redraw = true.
    let panel = ViewRect::new(ViewPoint::new(600.0, 440.0), ViewSize::new(180.0, 120.0));
    engine.set_minimap_override(Some(Some(panel)), None);
    let mut out = CanvasEffects::default();
    engine.take_pending_effects_into(&mut out);
    assert!(out.redraw);

    // Pending settled event fires and invalidates cached frame on drain.
    engine.set_viewport_settle_delay_secs(0.1);
    frame(&mut engine, &store);
    engine.set_viewport_size(ViewSize::new(920.0, 640.0));
    let scheduled = engine.take_pending_effects();
    let ViewportTimerAction::Schedule(wake) = scheduled.viewport_timer else {
        panic!("expected scheduled timer");
    };
    let settled = engine.on_viewport_settle_timer_elapsed_for(wake.generation);
    assert!(settled.redraw);
    assert!(
        settled
            .events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::ViewportSettled(_)))
    );
}

// #22: tick with deferred_routes or animated_edges_visible returns redraw: true;
// set_animated_edges_visible marks redraw when motion is enabled.
#[test]
fn tick_with_deferred_routes_or_animated_edges_requests_redraw() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let b = g.add_node(card(400.0, 100.0, 100.0, 60.0));
    g.add_edge(Edge::between_nodes(a, b));
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    engine.set_frame_budget_policy(FrameBudgetPolicy {
        max_dirty_routes_per_frame: Some(0),
        ..Default::default()
    });
    frame(&mut engine, &store);
    assert!(engine.wake_demand().motion.deferred_routes);
    assert!(engine.tick(&store, 0.016).redraw);

    // Clear route budget, settle frame, then enable animated edges.
    engine.set_frame_budget_policy(FrameBudgetPolicy::default());
    frame(&mut engine, &store);
    assert!(!engine.wake_demand().motion.deferred_routes);
    engine.set_animated_edges_visible(true);
    assert!(engine.wake_demand().redraw);
    assert!(engine.tick(&store, 0.016).redraw);

    // With reduce_motion enabled, animated edges do not force continuous redraws.
    engine.set_reduce_motion(true);
    frame(&mut engine, &store);
    assert!(!engine.tick(&store, 0.016).redraw);
}

// #23: CanvasEffects::merge reconciles wake; restore_bookmark emits FocusRootChanged with redraw.
#[test]
fn effects_merge_reconciles_wake_and_restore_bookmark_emits_focus_changed_with_redraw() {
    let mut a = CanvasEffects::default();
    a.redraw = true;
    let mut wa = CanvasWake::default();
    wa.redraw = true;
    a.wake = Some(wa);
    let mut b = CanvasEffects::default();
    b.redraw = false;
    b.wake = Some(CanvasWake::default());
    a.merge(b);
    assert!(a.redraw);
    assert!(a.wake.unwrap().redraw);

    // restore_bookmark changing ONLY focus_root (same viewport) emits FocusRootChanged & redraw=true.
    let mut g: Graph = Graph::new();
    let c = g.add_node(container(50.0, 50.0, 200.0, 150.0));
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    engine.set_focus_root(&store, Some(c));
    engine.save_bookmark("focused");
    engine.set_focus_root(&store, None);
    frame(&mut engine, &store);

    let fx = engine.goto_bookmark(&store, "focused", None).unwrap();
    assert!(fx.redraw);
    assert!(fx.wake.unwrap().redraw);
    assert!(fx.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::FocusRootChanged { root: Some(r), .. } if *r == c
    )));
}

// #24: sync_remote_receipt rejects cross-document receipts with StaleDocument and finalizes wake/cursor.
#[test]
fn sync_remote_receipt_rejects_cross_document_and_finalizes_rejection_effects() {
    let mut g1: Graph = Graph::new();
    g1.add_node(card(100.0, 100.0, 80.0, 50.0));
    let store1 = GraphStore::new(g1);
    let mut store2: GraphStore = GraphStore::new(Graph::new());
    let mut receipt_other = applied(
        store2
            .try_transaction_receipt(|tx| {
                tx.add_node_with_ports(card(10.0, 10.0, 80.0, 50.0), std::iter::empty())?;
                Ok::<(), StoreError>(())
            })
            .unwrap(),
    );

    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store1);

    let fx_doc = engine.sync_remote_receipt(&store1, &receipt_other);
    assert!(matches!(
        fx_doc.last_apply_outcome(),
        Some(ApplyOutcome::Rejected(CommitError::StaleDocument { .. }))
    ));
    assert_eq!(fx_doc.wake, Some(engine.wake_demand()));
    assert!(fx_doc.cursor.is_some());

    // Mismatched instance_id returns StaleInstance with finalized wake & cursor.
    receipt_other.document = store1.document_key().source_id();
    receipt_other.instance_id = Some(store1.document_key().instance_id().unwrap().wrapping_add(1));
    let fx_inst = engine.sync_remote_receipt(&store1, &receipt_other);
    assert_eq!(
        fx_inst.last_apply_outcome(),
        Some(&ApplyOutcome::Rejected(CommitError::StaleInstance))
    );
    assert_eq!(fx_inst.wake, Some(engine.wake_demand()));
    assert!(fx_inst.cursor.is_some());
}

// #25: on_hover respects NodeConnectHandleVisibility::SelectedOnly.
#[test]
fn hover_respects_selected_only_connect_handle_visibility() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(200.0, 200.0, 120.0, 80.0));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.connection.node_connect_handle_visibility = NodeConnectHandleVisibility::SelectedOnly;
    profile.connection.small_card_retreat_extent_px = 0.0;
    let mut engine = CanvasEngine::new(profile);
    let f0 = frame(&mut engine, &store);
    let a_center = f0.foreground_nodes[0].screen_rect().center().unwrap();

    // Hover unselected node -> no connect handles appear.
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(a_center.x, a_center.y)),
        InputContext::default(),
    );
    let f_unselected = frame(&mut engine, &store);
    assert!(f_unselected.connect_handles().is_empty());

    // Select node -> connect handles appear.
    engine.select_node(&store, Some(a));
    let f_selected = frame(&mut engine, &store);
    assert!(!f_selected.connect_handles().is_empty());
}

// #26: FrameHits::push_label_with_hit filters invalid (zero / NaN) hit rects.
#[test]
fn frame_hits_filters_invalid_label_hit_rects() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 200.0, 100.0, 60.0));
    let b = g.add_node(card(400.0, 200.0, 100.0, 60.0));
    let e = g.add_edge(Edge::between_nodes(a, b).with_label("lbl"));
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let mut f = frame(&mut engine, &store);
    let valid_vis = ViewRect::new(ViewPoint::new(260.0, 220.0), ViewSize::new(40.0, 20.0));
    let probe = ViewPoint::new(280.0, 230.0);

    let mut hits = engine.take_frame_hits_scratch();
    hits.clear();
    // Zero-size hit rect must be rejected rather than inserted into FrameHits.
    hits.push_label_with_hit(
        e,
        0,
        Some(valid_vis),
        Some(ViewRect::new(
            ViewPoint::new(260.0, 220.0),
            ViewSize::new(0.0, 20.0),
        )),
    );
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f, &mut hits),
        PublishHitsOutcome::Published
    );
    assert_ne!(
        f.hit_plan.pick(engine.view(), &store, probe),
        HitTarget::EdgeLabel(e, 0)
    );

    // NaN hit rect must also be rejected cleanly.
    let mut f2 = frame(&mut engine, &store);
    hits.clear();
    hits.push_label_with_hit(
        e,
        0,
        Some(valid_vis),
        Some(ViewRect::new(
            ViewPoint::new(f32::NAN, 220.0),
            ViewSize::new(40.0, 20.0),
        )),
    );
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f2, &mut hits),
        PublishHitsOutcome::Published
    );
    assert_ne!(
        f2.hit_plan.pick(engine.view(), &store, probe),
        HitTarget::EdgeLabel(e, 0)
    );
}

// #28: plan_wire_drop_creation avoids collapsed container headers.
#[test]
fn plan_wire_drop_creation_avoids_collapsed_container_header() {
    let mut g: Graph = Graph::new();
    let src = g.add_node(card(50.0, 100.0, 100.0, 60.0));
    let c = g.add_node(container(300.0, 100.0, 200.0, 160.0));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.connection.node_connect_handle_visibility =
        NodeConnectHandleVisibility::HoveredOrSelected;
    profile.connection.small_card_retreat_extent_px = 0.0;
    profile.connection.empty_wire_drop = EmptyWireDropPolicy::EmitWireDrop;
    let mut engine = CanvasEngine::new(profile);
    engine.set_view_container_collapsed_with_animation(&store, c, Some(true), false);
    engine.select_node(&store, Some(src));
    let f = frame(&mut engine, &store);
    let collapsed_rect = engine.view().node_rect(&store, c).unwrap();
    let handle = f
        .connect_handles()
        .iter()
        .find(|h| h.side == HandlePosition::Right)
        .unwrap();
    // Drop on empty canvas outside acquire_radius_px (24px) of the collapsed container header,
    // close enough that placing the 140x80 new card to the right would overlap it if unshifted.
    let drop_pt = CanvasPoint::new(
        collapsed_rect.left() - 40.0,
        collapsed_rect.center().unwrap().y,
    )
    .to_view_point(engine.viewport())
    .unwrap();
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(handle.screen_pos.x, handle.screen_pos.y)),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(drop_pt.x, drop_pt.y)),
        InputContext::default(),
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(drop_pt.x, drop_pt.y)),
        InputContext::default(),
    );
    let req = up
        .events
        .iter()
        .find_map(|ev| match ev {
            CanvasEvent::WireDropped(d) => Some(d),
            _ => None,
        })
        .expect("expected WireDropped");
    let plan = plan_wire_drop_creation(&store, engine.view(), req, WireDropPlanOptions::default())
        .expect("expected wire drop plan");
    let new_rect = CanvasRect::new(plan.position, CanvasSize::new(140.0, 80.0));
    assert!(
        !new_rect.intersects(collapsed_rect),
        "new card {:?} overlapped collapsed container header {:?}",
        new_rect,
        collapsed_rect
    );
}

// #29: HandleClip::cull clips/culls resize_bands against occluders and minimap.
#[test]
fn handle_clip_culls_resize_bands_against_occluders_and_minimap() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(200.0, 200.0, 200.0, 120.0));
    let store = GraphStore::new(g).with_policy(GraphPolicy::default().with_resizable(true));
    let mut profile = CanvasProfile::default();
    profile.scene.resize_handle_style = ResizeHandleStyle::CornersWithEdgeHit;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(a));

    // Place an occluder over the right edge band and minimap over the bottom edge band.
    let occ = ViewRect::new(ViewPoint::new(380.0, 210.0), ViewSize::new(40.0, 100.0));
    let map = ViewRect::new(ViewPoint::new(220.0, 300.0), ViewSize::new(160.0, 50.0));
    engine.set_occluders(&[occ]);
    engine.set_minimap_override(Some(Some(map)), None);
    let f = frame(&mut engine, &store);

    // Picking inside the occluded right edge or minimap-covered bottom edge must NEVER hit a resize handle.
    assert!(!matches!(
        f.hit_plan
            .pick(engine.view(), &store, ViewPoint::new(400.0, 260.0)),
        HitTarget::Resize(_, _)
    ));
    assert!(!matches!(
        f.hit_plan
            .pick(engine.view(), &store, ViewPoint::new(300.0, 320.0)),
        HitTarget::Resize(_, _)
    ));
    // Unoccluded left edge band still hits the Left resize handle.
    assert_eq!(
        f.hit_plan
            .pick(engine.view(), &store, ViewPoint::new(200.0, 260.0)),
        HitTarget::Resize(a, ResizeHandle::Left)
    );
}

// #30: handle_paste under HostShortcutPolicy::EmitEvent respects external_text_editing, inline editing, and Passthrough.
#[test]
fn handle_paste_emit_event_respects_text_editing_and_passthrough() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 80.0, 50.0));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.bindings.host_shortcut_policy = HostShortcutPolicy::EmitEvent;
    let mut engine = CanvasEngine::new(profile);
    frame(&mut engine, &store);

    // 1. external_text_editing
    engine.set_external_text_editing(true);
    let fx1 = engine.handle_paste(&mut store, None, false, |_, _| panic!("blocked"));
    assert!(!fx1.consumed && fx1.events.is_empty());
    engine.set_external_text_editing(false);

    // 2. inline editing
    let _ = engine.begin_edit(a);
    let fx2 = engine.handle_paste(&mut store, None, false, |_, _| panic!("blocked"));
    assert!(!fx2.consumed && fx2.events.is_empty());
    let _ = engine.end_edit(EditEndReason::Host, EndEditFocusPolicy::default(), false);

    // 3. ToolMode::Passthrough
    engine.set_tool_mode(ToolMode::Passthrough);
    let fx3 = engine.handle_paste(&mut store, None, false, |_, _| panic!("blocked"));
    assert!(!fx3.consumed && fx3.events.is_empty());

    // 4. Normal Select mode emits ShortcutRequested(Paste).
    engine.set_tool_mode(ToolMode::Select);
    let fx4 = engine.handle_paste(&mut store, None, false, |_, _| panic!("emit only"));
    assert!(fx4.consumed);
    assert!(
        fx4.events
            .contains(&CanvasEvent::ShortcutRequested(HostShortcut::Paste))
    );
}

// #31: Offscreen unbounded deferred preview is culled; MountPlan::clear_geometry drops route spare.
#[test]
fn offscreen_unbounded_deferred_preview_is_culled_and_mount_clear_drops_spare() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(50_000.0, 50_000.0, 100.0, 60.0));
    let b = g.add_node(card(50_400.0, 50_000.0, 100.0, 60.0));
    let offscreen_edge = g.add_edge(Edge::between_nodes(a, b));
    let c = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let d = g.add_node(card(400.0, 100.0, 100.0, 60.0));
    let visible_edge = g.add_edge(Edge::between_nodes(c, d));
    let store = GraphStore::new(g);

    let mut engine = CanvasEngine::default();
    engine.set_frame_budget_policy(FrameBudgetPolicy {
        max_dirty_routes_per_frame: Some(0),
        ..Default::default()
    });
    let mut mount = MountPlan::default();
    let mut f = FramePlan::default();
    engine.begin_frame_into(&store, VIEWPORT, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut f),
        FinishFrameStatus::Accepted
    );
    let painted: Vec<_> = f
        .edge_plan
        .resting_edges
        .iter()
        .chain(&f.edge_plan.elevated_edges)
        .filter_map(|item| item.authored_edge())
        .collect();
    assert!(painted.contains(&visible_edge));
    assert!(
        !painted.contains(&offscreen_edge),
        "offscreen unbounded deferred preview should be culled, painted={painted:?}"
    );

    // Switching to an empty document clears mount geometry including route budget spare cleanly.
    let empty: GraphStore = GraphStore::new(Graph::new());
    engine.begin_frame_into(&empty, VIEWPORT, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&empty, &mut mount, &[], &mut f),
        FinishFrameStatus::Accepted
    );
    assert!(f.edge_plan.resting_edges.is_empty());
}

// #32: ProjectedView gates container resize, group resize, expand_container preview, and uncommitted drop motion.
#[test]
fn projected_view_gates_container_resize_group_resize_expand_preview_and_hidden_drop() {
    let mut g: Graph = Graph::new();
    let c = g.add_node(container(100.0, 100.0, 240.0, 180.0));
    let ch = g.add_node(card(140.0, 150.0, 80.0, 50.0).with_container(c));
    let other = g.add_node(card(450.0, 150.0, 80.0, 50.0));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);

    // 1. Selected container emits NO resize handles under ProjectedView.
    engine.select_node(&store, Some(c));
    let fc = frame(&mut engine, &store);
    assert!(fc.resize_handles().is_empty());

    // 2. Multi-selected nodes emit NO group resize chrome under ProjectedView.
    engine.set_selection(
        &store,
        Selection {
            nodes: [ch, other].into_iter().collect(),
            ..Selection::default()
        },
    );
    let fg = frame(&mut engine, &store);
    assert!(fg.group_resize_bounds.is_none());
    assert!(fg.resize_handles().is_empty());

    // 3. Dragging child card outside container does NOT generate container resize preview under ProjectedView.
    engine.select_node(&store, Some(ch));
    let _ = frame(&mut engine, &store);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(170.0, 175.0)),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(360.0, 320.0)),
        InputContext::default(),
    );
    let fdrag = frame(&mut engine, &store);
    assert!(
        !fdrag.presentation.node_size_overrides.contains_key(&c),
        "ProjectedView must not produce expand_container size preview"
    );

    // 4. Uncommitted drop of visible node animates back and eventually settles with LayoutAnimationSettled.
    engine.dispatch_with_handlers(
        &mut store,
        CanvasInput::PointerUp(pointer(360.0, 320.0)),
        InputContext::default(),
        |_, _, _, _| None,
        |_, _, _| DropCommitOutcome::Noop,
    );
    assert!(engine.needs_tick());
    let mut settled = false;
    for _ in 0..120 {
        let fx = engine.tick(&store, 0.016);
        if fx
            .events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::LayoutAnimationSettled))
        {
            settled = true;
            break;
        }
    }
    assert!(
        settled,
        "expected uncommitted projected drop to animate back and settle"
    );
}

// #34: EdgeLabelPass::is_attach_target matches only the active attach label candidate.
#[test]
fn edge_label_pass_is_attach_target_matches_active_drop_candidate() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let b = g.add_node(card(450.0, 100.0, 100.0, 60.0));
    let c = g.add_node(card(100.0, 300.0, 100.0, 60.0));
    let d = g.add_node(card(450.0, 300.0, 100.0, 60.0));
    let _e1 = g.add_edge(Edge::between_nodes(a, b).with_label("first"));
    let e2 = g.add_edge(Edge::between_nodes(c, d).with_label("second"));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.drop.edge_drop_mode = EdgeDropMode::AttachOnLabelSpliceOnWire;
    let mut engine = CanvasEngine::new(profile);
    let mut f0 = frame(&mut engine, &store);
    let e2_label_pos = f0
        .edge_labels()
        .iter()
        .find(|l| l.edge == e2)
        .expect("e2 label")
        .screen_pos;
    let label_rect = ViewRect::new(
        ViewPoint::new(e2_label_pos.x - 24.0, e2_label_pos.y - 12.0),
        ViewSize::new(48.0, 24.0),
    );
    let mut hits = engine.take_frame_hits_scratch();
    hits.clear();
    hits.push_label(e2, 0, Some(label_rect));
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f0, &mut hits),
        PublishHitsOutcome::Published
    );

    // Drag an external payload onto the published label of `e2` so it becomes the attach target.
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "badge".into(),
            sample: pointer(e2_label_pos.x, e2_label_pos.y),
        }),
        InputContext::default(),
    );
    let f = frame(&mut engine, &store);
    let mut pass = EdgeLabelPass::default();
    let mut scratch = EdgeLabelPassScratch::default();
    let candidates = pass.prepare_candidates(
        &f,
        &store,
        &CanvasChromeStyle::gpui_defaults(),
        &mut scratch,
    );
    assert_eq!(candidates.len(), 2);
    let target_idx = f
        .edge_labels()
        .iter()
        .position(|l| l.edge == e2)
        .expect("e2 label present");
    let other_idx = 1 - target_idx;
    assert!(pass.is_attach_target(target_idx));
    assert!(!pass.is_attach_target(other_idx));
    assert!(!pass.is_attach_target(99));
}

// #35: apply_reveal_checked, restore_reveal, end_peek_reveal, and unfold_ancestors emit fold events consistently.
#[test]
fn reveal_and_unfold_emit_consistent_fold_events() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let mut child = card(260.0, 100.0, 100.0, 60.0);
    child.branch_parent = Some(root);
    let leaf = g.add_node(child);
    let c = g.add_node(container(100.0, 300.0, 220.0, 160.0));
    let c_leaf = g.add_node(card(140.0, 350.0, 80.0, 50.0).with_container(c));

    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);

    // Fold branch root and collapse container `c`.
    engine.set_view_collapsed_to_depth(&store, 0, false);
    engine.set_view_container_collapsed_with_animation(&store, c, Some(true), false);
    let _ = engine.drain_pending_events();

    // 1. reveal_node on folded branch leaf -> emits NodeFoldToggled { node: root, collapsed: false }.
    let (plan, fx_rev) = engine
        .reveal_node(&store, leaf, RevealOptions::default(), None)
        .expect("reveal leaf");
    assert!(fx_rev.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::NodeFoldToggled {
            node,
            collapsed: false,
            view_local: true,
        } if *node == root
    )));
    // restore_reveal -> emits NodeFoldToggled { node: root, collapsed: true }.
    let fx_rest = engine.restore_reveal(&store, &plan.restore, None);
    assert!(fx_rest.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::NodeFoldToggled {
            node,
            collapsed: true,
            view_local: true,
        } if *node == root
    )));

    // 2. begin_peek_reveal + end_peek_reveal on collapsed container member -> emits ContainerFoldChanged both ways.
    let (_, fx_peek) = engine
        .begin_peek_reveal(
            &store,
            RevealTarget::Node(c_leaf),
            RevealOptions::default(),
            None,
        )
        .expect("peek c_leaf");
    assert!(fx_peek.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::ContainerFoldChanged {
            node,
            collapsed: false,
        } if *node == c
    )));
    let fx_end = engine.end_peek_reveal(&store, None).expect("end peek");
    assert!(fx_end.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::ContainerFoldChanged {
            node,
            collapsed: true,
        } if *node == c
    )));

    // 3. unfold_ancestors queues NodeFoldToggled on pending events.
    let _ = engine.drain_pending_events();
    let unfolded = engine.unfold_ancestors(&store, leaf);
    assert_eq!(unfolded, vec![root]);
    let pending = engine.drain_pending_events();
    assert!(pending.iter().any(|ev| matches!(
        ev,
        CanvasEvent::NodeFoldToggled {
            node,
            collapsed: false,
            view_local: true,
        } if *node == root
    )));
}

// --- Round 2 Cross-Audit Group A Regressions ---

// #36 (A1-P1-1): Asymmetric projected-only hull hit-testing, drop, detach, and marquee selection cover header.
#[test]
fn asymmetric_projected_only_hull_supports_header_hit_drop_detach_and_marquee() {
    let mut g: Graph = Graph::new();
    let scope = g.add_node(card(10.0, 10.0, 40.0, 40.0));
    let c = g.add_node(container(100.0, 100.0, 240.0, 200.0));
    let child = g.add_node(card(130.0, 200.0, 180.0, 70.0).with_container(c));
    let outsider = g.add_node(card(460.0, 100.0, 80.0, 50.0));
    let mut store = GraphStore::new(g);

    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    // Asymmetric container frame: header spans y in [100, 170], child sits at y in [200, 270]
    // with 30px left/right/bottom margins -> projected hull only covers y in [170, 300].
    let proj_rect = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(240.0, 200.0),
    );
    engine.apply_projected_scope_patch(&store, scope, [], [(c, proj_rect)], [], true, false);
    let f = frame(&mut engine, &store);

    let header_pt = CanvasPoint::new(220.0, 125.0);
    let hull = engine.view().container_hull(c).expect("projected hull");
    assert!(
        !hull.contains_point(header_pt),
        "test setup requires header point to lie outside the symmetric projected hull"
    );

    // 1. Direct view pick & HitPlan live pick hit the container header.
    assert_eq!(
        engine
            .view()
            .pick_node(&store, ViewPoint::new(header_pt.x, header_pt.y)),
        Some(c)
    );
    assert_eq!(
        f.hit_plan.pick(
            engine.view(),
            &store,
            ViewPoint::new(header_pt.x, header_pt.y)
        ),
        HitTarget::Node(c)
    );

    // 2. Clicking & releasing on the header selects container `c`.
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(header_pt.x, header_pt.y)),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(header_pt.x, header_pt.y)),
        InputContext::default(),
    );
    assert!(engine.view().selection().nodes.contains(&c));

    // 3. Dropping an external item over the header targets InsideContainer(c) with full proj_rect bounds.
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "card".into(),
            sample: pointer(header_pt.x, header_pt.y),
        }),
        InputContext::default(),
    );
    let f_drop = frame(&mut engine, &store);
    let preview = f_drop
        .presentation
        .drop_preview
        .expect("container drop preview over header");
    assert!(matches!(
        preview.intent,
        DropIntent::InsideContainer { container } if container == c
    ));
    assert_eq!(preview.target_rect, Some(proj_rect));
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
        InputContext::default(),
    );

    // 4. Dragging `child` upward into the header (inside proj_rect, outside hull) does NOT detach it.
    let mut persistent = CanvasEngine::new(profile);
    persistent.sync(&store);
    persistent.apply_projected_scope_patch(&store, scope, [], [(c, proj_rect)], [], true, false);
    let _ = frame(&mut persistent, &store);
    // Start dragging child from its center (220, 235) up to header (220, 125) and release.
    persistent.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(220.0, 235.0)),
        InputContext::default(),
    );
    persistent.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(220.0, 125.0)),
        InputContext::default(),
    );
    let fx_up = persistent.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(220.0, 125.0)),
        InputContext::default(),
    );
    assert!(fx_up.consumed);
    assert_eq!(
        store.node(child).unwrap().container,
        Some(c),
        "dragging child into asymmetric projected header must not detach it"
    );

    // 5. Marquee crossing the top header border selects container `c` (while interior marquee does not).
    let _ = outsider;
    engine.set_selection(&store, Selection::default());
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(80.0, 115.0)),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(150.0, 145.0)),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(150.0, 145.0)),
        InputContext::default(),
    );
    assert!(
        engine.view().selection().nodes.contains(&c),
        "marquee crossing asymmetric header border must select container"
    );
}

// #37 (A1-P1-2 & A3-P1-3): Scope-owned vs external derived routes, invalid higher-scope rejection,
// stale lower-scope non-revival, policy toggle suspension/re-materialization, and forget_overrides recovery.
#[test]
fn projected_scope_derived_routes_preserve_external_reject_invalid_and_survive_toggles_and_deletions()
 {
    let mut g: Graph = Graph::new();
    let proj_c = g.add_node(container(300.0, 100.0, 200.0, 160.0));
    let pc = g.add_node(card(340.0, 140.0, 80.0, 50.0).with_container(proj_c));
    let u = g.add_node(card(40.0, 40.0, 80.0, 40.0));
    let v = g.add_node(card(40.0, 260.0, 80.0, 40.0));
    let s1 = g.add_node(card(10.0, 500.0, 40.0, 40.0));
    let s2 = g.add_node(card(80.0, 500.0, 40.0, 40.0));
    let s3 = g.add_node(card(160.0, 500.0, 40.0, 40.0));
    let mut scopes = [s1, s2, s3];
    scopes.sort();
    let [scope_a, scope_b, scope_c] = scopes;
    let e_shared = g.add_edge(Edge::between_nodes(u, v));
    let e_proj = g.add_edge(Edge::between_nodes(proj_c, v));

    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    let label_pt = |engine: &mut CanvasEngine, store: &GraphStore, edge: EdgeId| {
        let _ = frame(engine, store);
        engine
            .view()
            .edge_route(edge)
            .expect("resolved edge route")
            .path
            .label
            .point
    };

    // 1. External route is NEVER clobbered when a scope sets and clears the SAME edge.
    let ext_pt = CanvasPoint::new(180.0, 90.0);
    let scope_a_pt = CanvasPoint::new(220.0, 150.0);
    assert!(engine.set_derived_edge_routes(
        &store,
        [DerivedEdgeRoute::new(e_shared, vec![ext_pt]).with_label_center(Some(ext_pt))],
    ));
    engine.apply_projected_scope_patch(
        &store,
        scope_a,
        [],
        [],
        [DerivedEdgeRoute::new(e_shared, vec![scope_a_pt]).with_label_center(Some(scope_a_pt))],
        true,
        false,
    );
    assert_eq!(label_pt(&mut engine, &store, e_shared), scope_a_pt);
    engine.clear_projected_scope(&store, scope_a, false);
    assert!(engine.has_active_derived_route(e_shared));
    assert_eq!(
        label_pt(&mut engine, &store, e_shared),
        ext_pt,
        "clearing scope must restore external derived route"
    );

    // 2. Invalid route in higher scope (NaN / negative border_radius) never shadows valid lower scope.
    engine.clear_derived_edge_routes(&store);
    engine.apply_projected_scope_patch(
        &store,
        scope_a,
        [],
        [],
        [DerivedEdgeRoute::new(e_shared, vec![scope_a_pt]).with_label_center(Some(scope_a_pt))],
        true,
        false,
    );
    engine.apply_projected_scope_patch(
        &store,
        scope_b,
        [],
        [],
        [
            DerivedEdgeRoute::new(e_shared, vec![CanvasPoint::new(260.0, 150.0)])
                .with_border_radius(f32::NAN),
        ],
        true,
        false,
    );
    assert_eq!(
        label_pt(&mut engine, &store, e_shared),
        scope_a_pt,
        "NaN border_radius in higher scope must not shadow valid lower-scope route"
    );
    engine.apply_projected_scope_patch(
        &store,
        scope_b,
        [],
        [],
        [
            DerivedEdgeRoute::new(e_shared, vec![CanvasPoint::new(260.0, 150.0)])
                .with_border_radius(-4.0),
        ],
        true,
        false,
    );
    assert_eq!(label_pt(&mut engine, &store, e_shared), scope_a_pt);

    // 3. ProjectedView <-> PersistentDocument toggle suspends & re-materializes valid scope routes.
    let rect_a = CanvasRect::new(
        CanvasPoint::new(300.0, 100.0),
        CanvasSize::new(200.0, 160.0),
    );
    let rect_b = CanvasRect::new(CanvasPoint::new(330.0, 130.0), CanvasSize::new(100.0, 70.0));
    let proj_pt = CanvasPoint::new(250.0, 260.0);
    engine.apply_projected_scope_patch(
        &store,
        scope_a,
        [],
        [(proj_c, rect_a)],
        [
            DerivedEdgeRoute::new(e_shared, vec![scope_a_pt]).with_label_center(Some(scope_a_pt)),
            DerivedEdgeRoute::new(e_proj, vec![proj_pt]).with_label_center(Some(proj_pt)),
        ],
        true,
        false,
    );
    assert!(engine.has_active_derived_route(e_proj));
    assert!(engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::PersistentDocument));
    assert!(
        !engine.has_active_derived_route(e_proj),
        "scope-owned derived route must be suspended in PersistentDocument"
    );
    assert!(!engine.has_active_derived_route(e_shared));
    assert!(engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView));
    assert!(
        engine.has_active_derived_route(e_proj),
        "still-valid stamped scope route must re-materialize when returning to ProjectedView"
    );
    assert!(engine.has_active_derived_route(e_shared));

    // 4. forget_overrides on deleted higher scope root re-materializes lower scope route AND recomputes hull padding.
    let scope_b_pt = CanvasPoint::new(260.0, 150.0);
    engine.apply_projected_scope_patch(
        &store,
        scope_b,
        [],
        [(proj_c, rect_b)],
        [DerivedEdgeRoute::new(e_shared, vec![scope_b_pt]).with_label_center(Some(scope_b_pt))],
        true,
        false,
    );
    let hull_b = engine.view().container_hull(proj_c).unwrap().bounds();
    let _ = pc;
    let receipt = applied(
        store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Delete {
            nodes: vec![scope_b],
            edges: Vec::new(),
        }])),
    );
    let _ = engine.sync_remote_receipt(&store, &receipt);
    assert!(engine.has_active_derived_route(e_shared));
    assert_eq!(
        label_pt(&mut engine, &store, e_shared),
        scope_a_pt,
        "deleting higher scope root must re-materialize surviving lower-scope derived route"
    );
    let hull_after = engine.view().container_hull(proj_c).unwrap().bounds();
    assert!(
        hull_after.size.width > hull_b.size.width + 20.0,
        "deleting higher scope root must recompute projected hull padding from surviving frame (before={hull_b:?}, after={hull_after:?})"
    );

    // 5. Moving an endpoint + clearing a higher scope must NEVER revive a stale lower-scope route.
    assert!(scope_c > scope_a);
    engine.apply_projected_scope_patch(
        &store,
        scope_c,
        [],
        [],
        [DerivedEdgeRoute::new(e_shared, vec![scope_b_pt]).with_label_center(Some(scope_b_pt))],
        true,
        false,
    );
    let move_receipt =
        applied(
            store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::MoveNodes(vec![(
                u,
                CanvasPoint::new(140.0, 40.0),
            )])])),
        );
    let _ = engine.sync_remote_receipt(&store, &move_receipt);
    assert!(!engine.has_active_derived_route(e_shared));
    engine.clear_projected_scope(&store, scope_c, false);
    assert!(
        !engine.has_active_derived_route(e_shared),
        "clearing higher scope after endpoint move must never revive stale lower-scope route"
    );
}

// #38 (A1-P1-3): take_pending_effects_into mid-frame does not trigger an infinite redraw loop.
#[test]
fn take_pending_effects_into_mid_frame_does_not_re_dirty_redraw() {
    let mut g: Graph = Graph::new();
    g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let mut mount = MountPlan::default();
    let mut out = FramePlan::default();
    let mut fx = CanvasEffects::default();

    // Warm one frame so baseline is clean.
    engine.begin_frame_into(&store, VIEWPORT, &mut mount);
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut out),
        FinishFrameStatus::Accepted
    );
    assert!(!engine.wake_demand().redraw);

    // Trigger one redraw (pan), begin frame, call take_pending_effects_into MID-FRAME, then finish.
    assert!(
        engine
            .set_viewport(ViewportTransform::new(CanvasPoint::new(25.0, 10.0), 1.0).unwrap())
            .redraw
    );
    assert!(engine.wake_demand().redraw);
    engine.begin_frame_into(&store, VIEWPORT, &mut mount);
    engine.take_pending_effects_into(&mut fx);
    assert!(
        fx.redraw,
        "mid-frame pending effects still reports current dirty redraw"
    );
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut out),
        FinishFrameStatus::Accepted
    );
    assert!(
        !engine.wake_demand().redraw,
        "mid-frame take_pending_effects_into must not re-dirty redraw after finish_frame_into"
    );
}

// #39 (A1-P1-4): awaiting_drop_label_publish clears on remote sync and on occluded internal drag.
#[test]
fn awaiting_drop_label_publish_unlatches_on_remote_sync_and_occluded_internal_drag() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 200.0, 100.0, 60.0));
    let b = g.add_node(card(450.0, 200.0, 100.0, 60.0));
    let _dragged = g.add_node(card(100.0, 80.0, 80.0, 50.0));
    let e = g.add_edge(Edge::between_nodes(a, b).with_label("attach"));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.drop.edge_drop_mode = EdgeDropMode::AttachOnLabelSpliceOnWire;
    let mut engine = CanvasEngine::new(profile);
    let mut f0 = frame(&mut engine, &store);
    let label_pos = f0
        .edge_labels()
        .iter()
        .find(|l| l.edge == e)
        .expect("edge label")
        .screen_pos;
    let label_rect = ViewRect::new(
        ViewPoint::new(label_pos.x - 30.0, label_pos.y - 12.0),
        ViewSize::new(60.0, 24.0),
    );
    let mut hits = engine.take_frame_hits_scratch();
    hits.push_label(e, 0, Some(label_rect));
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f0, &mut hits),
        PublishHitsOutcome::Published
    );

    // Start internal drag of `dragged` onto the edge label.
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(140.0, 105.0)),
        InputContext::default(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(label_pos.x, label_pos.y)),
        InputContext::default(),
    );
    let f1 = frame(&mut engine, &store);
    assert!(matches!(
        f1.presentation.drop_preview.map(|p| p.intent),
        Some(DropIntent::AttachToEdge {
            edge,
            label_slot: Some(0),
            ..
        }) if edge == e
    ));
    // Notice we did NOT publish hits for f1 -> awaiting_drop_label_publish is now armed!

    // (a) Occluded internal drag move clears awaiting_drop_label_publish and drops occluded target.
    let occ = ViewRect::new(ViewPoint::new(600.0, 40.0), ViewSize::new(200.0, 200.0));
    engine.set_occluders(&[occ]);
    let fx_occ = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(650.0, 100.0)),
        InputContext::default(),
    );
    assert!(fx_occ.redraw, "occluded move must unlatch and advance drag");
    let f_occ = frame(&mut engine, &store);
    assert!(f_occ.presentation.drop_preview.is_none());
    engine.set_occluders(&[]);

    // Re-arm AttachToEdge label drop by publishing hits and moving back over the label.
    let mut f2 = frame(&mut engine, &store);
    let mut hits2 = engine.take_frame_hits_scratch();
    hits2.push_label(e, 0, Some(label_rect));
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f2, &mut hits2),
        PublishHitsOutcome::Published
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(label_pos.x, label_pos.y)),
        InputContext::default(),
    );
    let f3 = frame(&mut engine, &store);
    assert!(matches!(
        f3.presentation.drop_preview.map(|p| p.intent),
        Some(DropIntent::AttachToEdge {
            label_slot: Some(0),
            ..
        })
    ));

    // (b) Remote deletion of `e` unlatches awaiting_drop_label_publish during sync_remote_receipt.
    let del_receipt =
        applied(
            store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Delete {
                nodes: Vec::new(),
                edges: vec![e],
            }])),
        );
    let _ = engine.sync_remote_receipt(&store, &del_receipt);
    let fx_after = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(260.0, 320.0)),
        InputContext::default(),
    );
    assert!(
        fx_after.redraw,
        "remote sync removing attach target must clear awaiting_drop_label_publish so moves continue"
    );
}

// #40 (A1-P1-5): OverlayOwner::Edge rejects hidden/folded edges, prune_transients cleans overlays,
// and FrameHits published overlays occlude drag probes.
#[test]
fn edge_overlay_rejects_hidden_or_folded_edges_prunes_dead_overlays_and_frame_hits_occlude() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let mut child = card(340.0, 100.0, 100.0, 60.0);
    child.branch_parent = Some(root);
    let child_id = g.add_node(child);
    let mut hidden_edge = Edge::between_nodes(root, child_id);
    hidden_edge.hidden = true;
    let e_hidden = g.add_edge(hidden_edge);
    let e_vis = g.add_edge(Edge::between_nodes(root, child_id));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let _ = frame(&mut engine, &store);

    let ov_rect = ViewRect::new(ViewPoint::new(220.0, 60.0), ViewSize::new(80.0, 30.0));
    let ov_id = OverlayId::new(41);

    // 1. Hidden edge overlay must NOT hover the hidden edge.
    engine.register_edge_overlay(ov_id, ov_rect, e_hidden);
    let fx_h = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(250.0, 75.0)),
        InputContext::default(),
    );
    let _ = fx_h;
    assert_eq!(engine.presentation(&store).hovered_edge, None);

    // 2. Visible edge whose endpoints collapse via fold must NOT hover via overlay AND sync prunes it.
    engine.register_edge_overlay(ov_id, ov_rect, e_vis);
    engine.set_view_collapsed(&store, root, Some(true));
    let _ = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(250.0, 75.0)),
        InputContext::default(),
    );
    assert_eq!(
        engine.presentation(&store).hovered_edge,
        None,
        "edge folded into collapsed ancestor must not hover through OverlayOwner::Edge"
    );

    // 3. Stale node/edge overlays are pruned from self.overlays on sync so their rect stops occluding.
    engine.set_view_collapsed(&store, root, Some(false));
    let node_ov_rect = ViewRect::new(ViewPoint::new(500.0, 400.0), ViewSize::new(100.0, 60.0));
    engine.register_overlay(
        OverlayId::new(42),
        node_ov_rect,
        Some((
            child_id,
            ViewRect::new(ViewPoint::new(340.0, 100.0), ViewSize::new(100.0, 60.0)),
        )),
    );
    let del = applied(
        store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Delete {
            nodes: vec![child_id],
            edges: Vec::new(),
        }])),
    );
    let _ = engine.sync_remote_receipt(&store, &del);
    // Point inside the deleted node's old overlay rect should now hit Canvas, not Overlay!
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(540.0, 430.0)),
        InputContext::default(),
    );
    assert_eq!(
        engine.presentation(&store).hovered_target,
        HitTarget::Background
    );

    // 4. FrameHits::push_overlay occludes active drag drop previews via hit_plan.overlay_at(pos).
    let mut g2: Graph = Graph::new();
    let c = g2.add_node(container(100.0, 100.0, 300.0, 200.0));
    let mut store2 = GraphStore::new(g2);
    let mut eng2 = CanvasEngine::default();
    let mut f2 = frame(&mut eng2, &store2);
    let mut fh = eng2.take_frame_hits_scratch();
    fh.push_overlay(
        OverlayId::new(99),
        ViewRect::new(ViewPoint::new(180.0, 160.0), ViewSize::new(120.0, 80.0)),
        None,
    );
    assert_eq!(
        eng2.publish_frame_hits_reusing(&mut f2, &mut fh),
        PublishHitsOutcome::Published
    );
    eng2.dispatch(
        &mut store2,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "card".into(),
            sample: pointer(220.0, 190.0),
        }),
        InputContext::default(),
    );
    assert!(
        eng2.presentation(&store2).drop_preview.is_none(),
        "published FrameHits overlay must occlude drop preview over container {c:?}"
    );
}

// #41 (A1-P1-6 & A3-P1-2): Projected containers animate on animate: true and cancel springs on animate: false / policy switch.
#[test]
fn projected_containers_animate_when_requested_and_cancel_springs_on_clear_or_policy_switch() {
    let mut g: Graph = Graph::new();
    let scope = g.add_node(card(10.0, 10.0, 40.0, 40.0));
    let c = g.add_node(container(100.0, 100.0, 200.0, 160.0));
    let _child = g.add_node(card(130.0, 140.0, 80.0, 50.0).with_container(c));
    let store = GraphStore::new(g);

    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);

    let moved_rect = CanvasRect::new(
        CanvasPoint::new(360.0, 220.0),
        CanvasSize::new(220.0, 180.0),
    );
    // Pass `c` in both `positions` (intermediate) and `container_rects` (final) with animate: true.
    let fx = engine.apply_projected_scope_patch(
        &store,
        scope,
        [(c, CanvasPoint::new(200.0, 150.0))],
        [(c, moved_rect)],
        [],
        true,
        true,
    );
    assert!(fx.redraw);
    assert!(
        engine.is_layout_animating(),
        "projected container rect transition with animate=true must start spring motion"
    );
    let _ = engine.tick(&store, 0.016);
    let mid = engine.presented_pos(c).unwrap();
    assert!(
        mid.x > 100.0 && mid.x < 360.0,
        "container should interpolate smoothly from 100 toward 360, got {mid:?}"
    );

    // Clearing with animate: false must cancel the active container spring immediately.
    let fx_clear = engine.clear_projected_scope(&store, scope, false);
    assert!(fx_clear.redraw);
    assert!(
        !engine.is_layout_animating(),
        "clear_projected_scope(animate: false) must cancel active container springs"
    );
    assert_eq!(
        engine.presented_pos(c),
        Some(CanvasPoint::new(100.0, 100.0))
    );

    // Starting animation again, then switching policy to PersistentDocument cancels the spring.
    engine.apply_projected_scope_patch(&store, scope, [], [(c, moved_rect)], [], true, true);
    assert!(engine.is_layout_animating());
    assert!(engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::PersistentDocument));
    assert!(
        !engine.is_layout_animating(),
        "switching layout coordinate policy must cancel stale projected container springs"
    );
}

// #42 (A1-P2-1 & A1-P2-2): SwrRasterCache::commit drops zombie slots on oversize and skips 0-byte in-flight slots.
#[test]
fn swr_raster_cache_commit_avoids_zombie_slots_and_preserves_zero_byte_inflight_jobs() {
    let mut cache: SwrRasterCache<&str, u32> = SwrRasterCache::new(4, 100);

    // 1. Oversized commit on an uncached slot removes the zombie slot instead of leaking len().
    let req = cache.lookup_or_schedule("huge", 1, 1.0, true);
    let SwrLookup::Empty {
        request_bucket,
        generation,
    } = req.lookup
    else {
        panic!("expected Empty lookup");
    };
    assert!(!cache.commit("huge", 1, request_bucket, generation, 42, 150));
    assert_eq!(
        cache.len(),
        0,
        "oversized uncached commit leaked a zombie slot"
    );

    // 2. Byte-eviction skips 0-byte in-flight jobs even when they are older than cached entries.
    let pending = cache.lookup_or_schedule("inflight", 1, 1.0, true);
    let SwrLookup::Empty {
        request_bucket: pb,
        generation: pg,
    } = pending.lookup
    else {
        panic!("expected Empty lookup for inflight");
    };
    let req_a = cache.lookup_or_schedule("a", 1, 1.0, true);
    let SwrLookup::Empty {
        request_bucket: ab,
        generation: ag,
    } = req_a.lookup
    else {
        panic!("expected Empty lookup for a");
    };
    assert!(cache.commit("a", 1, ab, ag, 1, 60));
    let req_c = cache.lookup_or_schedule("c", 1, 1.0, true);
    let SwrLookup::Empty {
        request_bucket: cb,
        generation: cg,
    } = req_c.lookup
    else {
        panic!("expected Empty lookup for c");
    };
    assert!(cache.commit("c", 1, cb, cg, 2, 60));
    // "a" (60 bytes) should be evicted while 0-byte in-flight "inflight" survives and commits!
    assert_eq!(cache.in_flight(&"inflight"), Some((pb, pg)));
    assert!(cache.commit("inflight", 1, pb, pg, 3, 30));
    assert_eq!(cache.byte_size(), 90);
}

// #43 (A1-P2-3): FramePlan::indicator_obstacles includes collapsed backdrop containers.
#[test]
fn indicator_obstacles_include_collapsed_backdrop_containers() {
    let mut g: Graph = Graph::new();
    let c = g.add_node(container(100.0, 100.0, 200.0, 160.0));
    let _child = g.add_node(card(130.0, 140.0, 80.0, 50.0).with_container(c));
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let safe = ViewRect::new(ViewPoint::default(), VIEWPORT);

    // Expanded backdrop container is NOT an indicator obstacle.
    let f_exp = frame(&mut engine, &store);
    assert!(
        f_exp
            .backdrop_nodes
            .iter()
            .any(|n| n.id == c && !n.container_collapsed)
    );
    let expanded_rect = f_exp
        .backdrop_nodes
        .iter()
        .find(|n| n.id == c)
        .unwrap()
        .screen_rect();
    assert!(!f_exp.indicator_obstacles(safe).any(|r| r == expanded_rect));

    // Collapsed backdrop container IS an indicator obstacle.
    engine.set_view_container_collapsed(&store, c, Some(true));
    let f_col = frame(&mut engine, &store);
    let collapsed_rect = f_col
        .backdrop_nodes
        .iter()
        .find(|n| n.id == c && n.container_collapsed)
        .expect("collapsed backdrop container")
        .screen_rect();
    assert!(
        f_col.indicator_obstacles(safe).any(|r| r == collapsed_rect),
        "collapsed backdrop container must appear in indicator_obstacles"
    );
}

// #44 (A1-P2-5): resolve_splice_anchors backtracks under ConnectionMode::Loose when first Single port blocks out_anchor.
#[test]
fn resolve_splice_anchors_backtracks_under_loose_mode_for_single_capacity_ports() {
    let mut g: Graph = Graph::new();
    let src = g.add_node(card(0.0, 0.0, 100.0, 60.0));
    let src_out = g.add_port(Port::new(src, "out", PortDirection::Out));
    let dst = g.add_node(card(400.0, 0.0, 100.0, 60.0));
    let dst_in = g.add_port(Port::new(dst, "in", PortDirection::In));
    let edge = g.add_edge(Edge::with_anchors(
        src,
        EdgeAnchor::port(src_out),
        dst,
        EdgeAnchor::port(dst_in),
        (),
    ));

    let mid = g.add_node(card(200.0, 0.0, 100.0, 60.0));
    // p1 (In, Single) is compatible with BOTH src_out and dst_in;
    // p2 (Out, Single) is compatible ONLY with src_out -> resolve(true) prefers In-direction p1
    // first regardless of UUID order, then must backtrack to (in=p2, out=p1)!
    let p1 =
        g.add_port(Port::new(mid, "p1", PortDirection::In).with_capacity(PortCapacity::Single));
    let p2 =
        g.add_port(Port::new(mid, "p2", PortDirection::Out).with_capacity(PortCapacity::Single));

    let store = GraphStore::new(g)
        .with_policy(GraphPolicy::default().with_connection_mode(ConnectionMode::Loose));
    let resolved = resolve_splice_anchors(
        &store,
        edge,
        mid,
        SpliceAnchorPolicy::AutoCompatible,
        |out_port, in_port| {
            // (src_out, p1) valid, (src_out, p2) valid, (p1, dst_in) valid, (p2, dst_in) INVALID!
            !(out_port == p2 && in_port == dst_in)
        },
    )
    .expect("Loose mode should backtrack from p1 to (in=p2, out=p1)");
    assert_eq!(resolved.in_anchor, EdgeAnchor::port(p2));
    assert_eq!(resolved.out_anchor, EdgeAnchor::port(p1));
}

// #45 (A1-P2-6): reset_profile_preserving_view detects ProjectedView -> PersistentDocument immediately.
#[test]
fn reset_profile_preserving_view_clears_projected_state_on_policy_transition() {
    let mut g: Graph = Graph::new();
    let scope = g.add_node(card(10.0, 10.0, 40.0, 40.0));
    let c = g.add_node(container(100.0, 100.0, 200.0, 160.0));
    let child = g.add_node(card(130.0, 140.0, 80.0, 50.0).with_container(c));
    let e = g.add_edge(Edge::between_nodes(scope, child));
    let store = GraphStore::new(g);

    let mut projected = CanvasProfile::default();
    projected.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(projected);
    engine.sync(&store);
    let proj_rect = CanvasRect::new(
        CanvasPoint::new(110.0, 110.0),
        CanvasSize::new(220.0, 180.0),
    );
    engine.apply_projected_scope_patch(
        &store,
        scope,
        [],
        [(c, proj_rect)],
        [DerivedEdgeRoute::new(
            e,
            vec![CanvasPoint::new(90.0, 100.0)],
        )],
        true,
        false,
    );
    assert!(!engine.view().view_container_rect_overrides().is_empty());
    assert!(engine.view().container_hull(c).is_some());

    let mut persistent = CanvasProfile::default();
    persistent.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::PersistentDocument;
    engine.reset_profile_preserving_view(persistent);
    // Immediately after reset (before next sync), projected overrides and hulls are cleared!
    assert!(engine.view().view_container_rect_overrides().is_empty());
    assert!(engine.view().container_hull(c).is_none());
    engine.sync(&store);
    assert!(!engine.has_active_derived_route(e));
}

// #46 (A1-P2-7): CanvasEffects::merge is strictly associative for (Some(wA), Some(wB), None+flags).
#[test]
fn canvas_effects_merge_is_strictly_associative_across_unwaked_demand_flags() {
    let mut wake_vis = CanvasWake::default();
    wake_vis.motion.deferred_routes = true;
    let mut a = CanvasEffects::default();
    a.wake = Some(wake_vis);
    a.needs_visual_frame = true;

    let mut b = CanvasEffects::default();
    b.wake = Some(CanvasWake::default());

    let mut c = CanvasEffects::default();
    c.needs_visual_frame = true;

    let mut left = a.clone();
    left.merge(b.clone());
    left.merge(c.clone());

    let mut bc = b.clone();
    bc.merge(c.clone());
    let mut right = a.clone();
    right.merge(bc);

    assert_eq!(left, right);
    assert_eq!(left.wake, None);
    assert!(left.needs_visual_frame);

    // Also verify camera-tick variant.
    let mut wake_cam = CanvasWake::default();
    wake_cam.motion.viewport_animation = true;
    a.wake = Some(wake_cam);
    a.needs_tick = true;
    a.needs_visual_frame = true;
    c.needs_tick = true;
    c.needs_visual_frame = true;

    let mut left2 = a.clone();
    left2.merge(b.clone());
    left2.merge(c.clone());
    let mut bc2 = b;
    bc2.merge(c);
    let mut right2 = a;
    right2.merge(bc2);
    assert_eq!(left2, right2);
    assert_eq!(left2.wake, None);
}

// #47 (A1-P2-8): HandleClip::cull preserves back-to-front z-order of resize_bands when splitting.
#[test]
fn handle_clip_cull_preserves_resize_bands_z_order_when_splitting_back_node() {
    let mut g: Graph = Graph::new();
    // Back node has a top edge band at y=100 spanning x in [100, 300];
    // front node (z_index = 1) overlaps its right half at x in [200, 340], y in [100, 200].
    let back = g.add_node(card(100.0, 100.0, 200.0, 120.0));
    let front = g.add_node(card(200.0, 100.0, 140.0, 120.0).with_z_index(1));
    let store = GraphStore::new(g).with_policy(GraphPolicy::default().with_resizable(true));
    let mut profile = CanvasProfile::default();
    profile.scene.resize_handle_style = ResizeHandleStyle::CornersWithEdgeHit;
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    engine.set_selection(
        &store,
        Selection {
            nodes: [back, front].into_iter().collect(),
            ..Selection::default()
        },
    );
    // Occluder cuts across the middle of `back`'s top band (x in [140, 180]), splitting it into
    // two strips [100, 140] and [180, 300]. The second strip overlaps `front`'s top band [200, 340]!
    let occ = ViewRect::new(ViewPoint::new(140.0, 90.0), ViewSize::new(40.0, 25.0));
    engine.set_occluders(&[occ]);
    let f = frame(&mut engine, &store);

    // Hovering the overlapping top band at (250, 100) must pick `front`, NOT `back`'s split strip.
    assert_eq!(
        f.hit_plan
            .pick(engine.view(), &store, ViewPoint::new(250.0, 100.0)),
        HitTarget::Resize(front, ResizeHandle::Top)
    );
}

// #48 (A1-P2-9): Releasing Space does not end a SpacePan initiated by a rebound key.
#[test]
fn space_pan_rebound_key_is_not_released_by_unrelated_space_up() {
    let mut g: Graph = Graph::new();
    g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let mut overrides = KeymapOverrides::default();
    overrides.bind(
        KeyChord::new(LogicalKey::Char('h'), ModifiersState::default()),
        KeyBinding::SpacePan(true),
    );
    engine.set_keymap_overrides(overrides);
    let _ = frame(&mut engine, &store);

    // Press rebound 'h' -> enters space-pan mode.
    let h_down = KeySample::new(LogicalKey::Char('h'), ModifiersState::default());
    let fx_down = engine.dispatch(&mut store, CanvasInput::Key(h_down), focused_ctx());
    assert_eq!(fx_down.cursor, Some(CursorHint::Grab));

    // Releasing Space (not the key that started pan!) must NOT end the pan.
    let space_up = KeySample::new(LogicalKey::Space, ModifiersState::default()).with_pressed(false);
    let fx_space = engine.dispatch(&mut store, CanvasInput::Key(space_up), focused_ctx());
    assert_eq!(
        fx_space.cursor,
        Some(CursorHint::Grab),
        "Space release must not terminate a pan started by rebound key 'h'"
    );

    // Releasing 'h' ends the pan.
    let fx_up = engine.dispatch(
        &mut store,
        CanvasInput::Key(h_down.with_pressed(false)),
        focused_ctx(),
    );
    assert_ne!(fx_up.cursor, Some(CursorHint::Grab));
}

// #49 (A2-P2-3): SVG ForkWingAccumulator shares trunk color/dash/opacity across varying widths and gradients.
#[test]
fn svg_export_fork_trunk_shares_stroke_across_widths_and_strips_gradient() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(0.0, 100.0, 100.0, 60.0));
    let c1 = g.add_node(card(260.0, 40.0, 100.0, 60.0).with_branch_parent(root, 0));
    let _c2 = g.add_node(card(260.0, 180.0, 100.0, 60.0).with_branch_parent(root, 1));
    let store = GraphStore::new(g);

    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::fork_spine()));
    view.sync_graph(&store);
    view.refresh_routes(&store);

    let edge_style = |item: &EdgePaintItem| {
        let width = if item.effective_target == c1 {
            2.0
        } else {
            5.0
        };
        let grad = if item.effective_target == c1 {
            "#2563eb"
        } else {
            "#16a34a"
        };
        SvgEdgeStyle::default()
            .with_gradient("#e11d48", grad)
            .with_stroke_width(width)
            .with_opacity(0.8)
            .with_dash_array("4 2")
            .with_dash_offset(1.0)
    };
    let callbacks = SvgExportCallbacks::new().with_edge_style(&edge_style);
    let svg = export_svg_with(&store, &view, &SvgExportOptions::default(), &callbacks);
    let trunk_line = svg
        .lines()
        .find(|line| line.contains("data-trunk="))
        .expect("exported SVG must contain a fork trunk path");
    assert!(
        trunk_line.contains("stroke=\"#e11d48\""),
        "trunk lost shared stroke color when child widths/gradients differed: {trunk_line}"
    );
    assert!(
        trunk_line.contains("stroke-width=\"2\""),
        "trunk should use minimum wing stroke width (2): {trunk_line}"
    );
    assert!(
        trunk_line.contains("stroke-dasharray=\"4 2\"")
            && trunk_line.contains("stroke-dashoffset=\"1\""),
        "trunk lost shared dash style: {trunk_line}"
    );
    assert!(
        !trunk_line.contains("url(#"),
        "trunk must not apply a gradient_end_color: {trunk_line}"
    );
}

// #50 (A2-P2-6): EdgeLabelPass::prepare_candidates_with_attach and candidates_mut support single-pass measurement.
#[test]
fn edge_label_pass_prepare_candidates_with_attach_and_candidates_mut_work_in_one_pass() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let b = g.add_node(card(420.0, 100.0, 100.0, 60.0));
    let c = g.add_node(card(100.0, 280.0, 100.0, 60.0));
    let d = g.add_node(card(420.0, 280.0, 100.0, 60.0));
    let _e1 = g.add_edge(Edge::between_nodes(a, b).with_label("first"));
    let e2 = g.add_edge(Edge::between_nodes(c, d).with_label("second"));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.drop.edge_drop_mode = EdgeDropMode::AttachOnLabelSpliceOnWire;
    let mut engine = CanvasEngine::new(profile);
    let mut f0 = frame(&mut engine, &store);
    let e2_pos = f0
        .edge_labels()
        .iter()
        .find(|l| l.edge == e2)
        .unwrap()
        .screen_pos;
    let mut hits = engine.take_frame_hits_scratch();
    hits.push_label(
        e2,
        0,
        Some(ViewRect::new(
            ViewPoint::new(e2_pos.x - 24.0, e2_pos.y - 12.0),
            ViewSize::new(48.0, 24.0),
        )),
    );
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f0, &mut hits),
        PublishHitsOutcome::Published
    );
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "badge".into(),
            sample: pointer(e2_pos.x, e2_pos.y),
        }),
        InputContext::default(),
    );
    let f = frame(&mut engine, &store);
    let mut pass = EdgeLabelPass::default();
    let mut scratch = EdgeLabelPassScratch::default();
    let (attach_target, candidates) = pass.prepare_candidates_with_attach(
        &f,
        &store,
        &CanvasChromeStyle::gpui_defaults(),
        &mut scratch,
    );
    assert_eq!(attach_target, Some((e2, 0)));
    for (item, cand) in f.edge_labels().iter().zip(candidates.iter_mut()) {
        cand.size = if attach_target == Some((item.edge, item.label_index)) {
            ViewSize::new(96.0, 32.0)
        } else {
            ViewSize::new(64.0, 24.0)
        };
    }
    assert_eq!(pass.candidates_mut().len(), 2);
    let target_idx = f.edge_labels().iter().position(|l| l.edge == e2).unwrap();
    assert_eq!(
        pass.candidates_mut()[target_idx].size,
        ViewSize::new(96.0, 32.0)
    );
}

// ---------------------------------------------------------------------------
// Round-3 core audit regression suite (items 1-6, 8-20)
// ---------------------------------------------------------------------------

// R3 #1: Dismissing an inline editor by clicking measured EdgeLabel / Host / scaled
// OffscreenIndicator or via RightClickOrPan still fires the target click / context menu.
#[test]
fn r3_dismissing_editor_by_clicking_measured_parts_and_right_click_succeeds() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(80.0, 80.0, 100.0, 60.0));
    let b = g.add_node(card(460.0, 80.0, 100.0, 60.0));
    let off = g.add_node(card(2400.0, 200.0, 100.0, 60.0));
    let e = g.add_edge(Edge::between_nodes(a, b).with_label("rel"));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.bindings.pan_button = PanButtons::Right;
    profile.bindings.context_menu = true;
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::Active {
        max_indicators: 8,
        cluster_distance_px: 24.0,
        selected_only: false,
        include_containers: true,
    };
    profile.interaction.offscreen_indicator_click_policy = OffscreenIndicatorClickPolicy::EmitEvent;
    let mut engine = CanvasEngine::new(profile);

    let host_id = HostPartId(77);
    let host_rect = ViewRect::new(ViewPoint::new(260.0, 360.0), ViewSize::new(80.0, 40.0));

    let publish_all = |engine: &mut CanvasEngine, store: &GraphStore| {
        let mut f = frame(engine, store);
        let label_pos = f
            .edge_labels()
            .iter()
            .find(|l| l.edge == e)
            .unwrap()
            .screen_pos;
        let label_rect = ViewRect::new(
            ViewPoint::new(label_pos.x - 30.0, label_pos.y - 14.0),
            ViewSize::new(60.0, 28.0),
        );
        let ind = f
            .offscreen_indicators()
            .iter()
            .find(|item| item.representative == off)
            .expect("offscreen indicator")
            .screen_rect;
        // Publish a scaled native indicator rect extending 30 px left of the canonical rect.
        let scaled_ind = ViewRect::new(
            ViewPoint::new(ind.origin.x - 30.0, ind.origin.y),
            ViewSize::new(ind.size.width + 30.0, ind.size.height),
        );
        let mut hits = engine.take_frame_hits_scratch();
        hits.push_label(e, 0, Some(label_rect));
        hits.push_host_part(host_id, host_rect, CanvasPaintLayer::AboveForeground);
        hits.push_offscreen_indicator(off, scaled_ind);
        assert_eq!(
            engine.publish_frame_hits_reusing(&mut f, &mut hits),
            PublishHitsOutcome::Published
        );
        (label_pos, ind, scaled_ind)
    };

    // 1a. Click measured EdgeLabel while editing `a`.
    frame(&mut engine, &store);
    engine.begin_edit(a);
    let (label_pos, _, _) = publish_all(&mut engine, &store);
    let down = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    assert!(down.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::EditingNodeChanged {
            previous: Some(id),
            current: None,
            reason: EditEndReason::ClickedOutside
        } if *id == a
    )));
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    assert!(up.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::EdgeLabelClicked {
            edge,
            label_index: 0,
            ..
        } if *edge == e
    )));
    assert!(up.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::PartClicked {
            part: CanvasPart::EdgeLabel { edge, slot: 0 },
            ..
        } if *edge == e
    )));
    assert!(engine.view().selection().edges.contains(&e));

    // 1b. Click measured HostPart while editing `a`.
    engine.begin_edit(a);
    publish_all(&mut engine, &store);
    let hp = host_rect.center().unwrap();
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(hp.x, hp.y)),
        focused_ctx(),
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(hp.x, hp.y)),
        focused_ctx(),
    );
    assert!(up.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::PartClicked {
            part: CanvasPart::Host(id),
            ..
        } if *id == host_id
    )));

    // 1c. Click scaled OffscreenIndicator outside canonical rect while editing `a`.
    engine.begin_edit(a);
    let (_, ind, scaled_ind) = publish_all(&mut engine, &store);
    let click_pt = ViewPoint::new(scaled_ind.origin.x + 6.0, scaled_ind.origin.y + 8.0);
    assert!(!ind.contains_point(click_pt));
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(click_pt.x, click_pt.y)),
        focused_ctx(),
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(click_pt.x, click_pt.y)),
        focused_ctx(),
    );
    assert!(up.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::OffscreenIndicatorClicked { representative, .. } if *representative == off
    )));

    // 1d. RightClickOrPan on measured EdgeLabel while editing `a` preserves EdgeLabel in menu.
    engine.set_selection(&store, Selection::default());
    engine.begin_edit(a);
    let (label_pos, _, _) = publish_all(&mut engine, &store);
    let rsample = PointerSample::new(
        label_pos,
        PointerButton::Right,
        ModifiersState::default(),
        VIEWPORT,
        2.0,
        1,
    );
    engine.dispatch(&mut store, CanvasInput::PointerDown(rsample), focused_ctx());
    let up = engine.dispatch(&mut store, CanvasInput::PointerUp(rsample), focused_ctx());
    assert!(up.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::ContextMenuRequested(req)
            if req.part == CanvasPart::EdgeLabel { edge: e, slot: 0 }
    )));

    // 1e. Occlusion on PointerUp blocks the fallback.
    engine.begin_edit(a);
    publish_all(&mut engine, &store);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(hp.x, hp.y)),
        focused_ctx(),
    );
    let mut occluded_ctx = focused_ctx();
    occluded_ctx.over_occluder = true;
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(hp.x, hp.y)),
        occluded_ctx,
    );
    assert!(
        !up.events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::PartClicked { .. }))
    );
}

// R3 #2: Interior marquee and lasso inside an asymmetric projected container must not
// select the container via its inner projected-only hull.
#[test]
fn r3_interior_marquee_and_lasso_inside_asymmetric_projected_container_skip_container() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(20.0, 20.0, 40.0, 40.0));
    let cont = g.add_node(container(100.0, 100.0, 500.0, 300.0));
    let child = g.add_node(card(140.0, 140.0, 80.0, 60.0).with_container(cont));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    // Asymmetric projected frame: child sits near left edge (140..220), leaving right space
    // inside `cont` (260..580) where the inner projected-only hull boundary lies inside `cont`.
    let projected_cont = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(500.0, 300.0),
    );
    engine.apply_projected_scope_patch(
        &store,
        root,
        [(child, CanvasPoint::new(140.0, 140.0))],
        [(cont, projected_cont)],
        [],
        true,
        false,
    );
    frame(&mut engine, &store);
    assert!(engine.view().container_hull(cont).is_some());

    // Interior marquee (starting below the 36 px header) crossing the inner hull's right
    // boundary while remaining strictly inside `projected_cont` (100..600 x 100..400).
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(230.0, 170.0)),
        focused_ctx(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(340.0, 290.0)),
        focused_ctx(),
    );
    assert!(engine.presentation(&store).marquee_rect.is_some());
    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(340.0, 290.0)),
        focused_ctx(),
    );
    assert!(
        !engine.view().selection().nodes.contains(&cont),
        "interior marquee must not select asymmetric projected container"
    );

    // Interior lasso completely inside `projected_cont` crossing the inner hull boundary.
    engine.set_tool_mode(ToolMode::Lasso);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(230.0, 170.0)),
        focused_ctx(),
    );
    for (x, y) in [(340.0, 170.0), (340.0, 290.0), (230.0, 290.0)] {
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(x, y)),
            focused_ctx(),
        );
    }
    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(230.0, 290.0)),
        focused_ctx(),
    );
    assert!(
        !engine.view().selection().nodes.contains(&cont),
        "interior lasso must not select asymmetric projected container"
    );
}

// R3 #3: reset_profile_preserving_view retains pane-local host configuration.
#[test]
fn r3_reset_profile_preserving_view_retains_pane_local_host_config() {
    let mut g: Graph = Graph::new();
    let _a = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);

    let mut keymap = KeymapOverrides::default();
    keymap.bind(
        KeyChord::new(LogicalKey::Char('k'), ModifiersState::default()),
        KeyBinding::Action(CanvasKeyAction::SelectAll),
    );
    engine.set_keymap_overrides(keymap.clone());
    let occluder = ViewRect::new(ViewPoint::new(0.0, 0.0), ViewSize::new(120.0, 48.0));
    engine.set_occluders(&[occluder]);
    let panel = ViewRect::new(ViewPoint::new(620.0, 460.0), ViewSize::new(180.0, 120.0));
    engine.set_minimap_override(Some(Some(panel)), Some(14.0));
    engine.set_animated_edges_visible(true);
    engine.set_viewport_settle_delay_secs(0.42);

    let mut next_profile = CanvasProfile::default();
    next_profile.scene.show_bend_handles = false;
    engine.reset_profile_preserving_view(next_profile);

    assert_eq!(engine.keymap_overrides(), &keymap);
    assert_eq!(engine.occluders(), &[occluder]);
    assert_eq!(engine.minimap_panel_rect(), Some(panel));
    assert!(engine.tick_breakdown().animated_edges);
    assert!(!engine.profile().scene.show_bend_handles);

    // Verify minimap padding & settle delay survived reset.
    engine.set_viewport_size(ViewSize::new(940.0, 640.0));
    let wake = engine
        .wake_demand()
        .settle
        .expect("pending settle wake after resize");
    assert!((wake.delay_secs - 0.42).abs() < 1e-5);
    let f_after = frame(&mut engine, &store);
    let proj_after = f_after.minimap_projection.expect("minimap projection");
    assert_eq!(proj_after.panel_rect, panel);
    // Compare against a fresh engine with default 8 px padding to confirm 14 px padding survived.
    let mut default_pad = CanvasEngine::new(next_profile);
    default_pad.set_minimap_override(Some(Some(panel)), None);
    default_pad.set_viewport(engine.viewport());
    let f_default = frame(&mut default_pad, &store);
    let proj_default = f_default.minimap_projection.expect("default projection");
    assert!(
        proj_after.scale < proj_default.scale,
        "14 px padding should yield tighter scale than 8 px default: {} vs {}",
        proj_after.scale,
        proj_default.scale
    );
}

// R3 #4: begin_edit / set_editing_node(Some(_)) and Escape during editing clear space_pan.
#[test]
fn r3_edit_entry_and_escape_clear_space_pan() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);

    let space_down = KeySample::new(LogicalKey::Space, ModifiersState::default());
    let fx = engine.dispatch(&mut store, CanvasInput::Key(space_down), focused_ctx());
    assert_eq!(fx.cursor, Some(CursorHint::Grab));

    let fx = engine.begin_edit(a);
    assert_eq!(engine.editing_node(), Some(a));
    assert_ne!(fx.cursor, Some(CursorHint::Grab));

    // Close edit and verify space pan did not remain latched.
    let fx = engine.end_edit(EditEndReason::Host, EndEditFocusPolicy::Preserve, false);
    assert_ne!(fx.cursor, Some(CursorHint::Grab));

    // Repeat with set_editing_node(Some(a)).
    let fx = engine.dispatch(&mut store, CanvasInput::Key(space_down), focused_ctx());
    assert_eq!(fx.cursor, Some(CursorHint::Grab));
    engine.set_editing_node(Some(a));
    let esc = KeySample::new(LogicalKey::Escape, ModifiersState::default());
    let fx = engine.dispatch(&mut store, CanvasInput::Key(esc), focused_ctx());
    assert_eq!(engine.editing_node(), None);
    assert_ne!(fx.cursor, Some(CursorHint::Grab));
}

// R3 #5: PointerLeave clears over_overlay / over_occluder latches, and resolved_cursor
// respects FrameHits-published overlays.
#[test]
fn r3_pointer_leave_clears_occlusion_latches_and_cursor_respects_published_overlays() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 140.0, 80.0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let mut f = frame(&mut engine, &store);

    // 5a. Published FrameHits overlay overrides underlying card Pointer cursor to Default.
    let overlay_rect = ViewRect::new(ViewPoint::new(110.0, 110.0), ViewSize::new(60.0, 40.0));
    let mut hits = engine.take_frame_hits_scratch();
    hits.push_overlay(OverlayId::new(10), overlay_rect, None);
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f, &mut hits),
        PublishHitsOutcome::Published
    );
    let hover = engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(130.0, 125.0)),
        InputContext::default(),
    );
    assert_eq!(hover.cursor, Some(CursorHint::Default));

    // 5b. PointerLeave clears over_overlay & over_occluder latches (idle and external drag).
    let mut ctx = InputContext::default();
    ctx.over_overlay = Some(OverlayId::new(10));
    ctx.over_occluder = true;
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(500.0, 500.0)),
        ctx,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerLeave,
        InputContext::default(),
    );
    let fx = engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(LogicalKey::Space, ModifiersState::default())),
        focused_ctx(),
    );
    assert_eq!(
        fx.cursor,
        Some(CursorHint::Grab),
        "over_overlay/over_occluder latch must clear on PointerLeave"
    );
    engine.dispatch(
        &mut store,
        CanvasInput::Key(
            KeySample::new(LogicalKey::Space, ModifiersState::default()).with_pressed(false),
        ),
        focused_ctx(),
    );

    // External drag pause on PointerLeave also clears occlusion latches.
    let mut drag_ctx = InputContext::default();
    drag_ctx.over_occluder = true;
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "item".into(),
            sample: pointer(150.0, 140.0),
        }),
        drag_ctx,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerLeave,
        InputContext::default(),
    );
    // Moving back onto an unoccluded point (outside the published overlay) should resume drop.
    let resumed = engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Move(pointer(210.0, 140.0))),
        InputContext::default(),
    );
    assert!(resumed.redraw);
    let _ = a;
}

// R3 #6: sync_remote_receipt deleting/hiding focus_root closes active editor with FocusRootChanged.
#[test]
fn r3_remote_receipt_deleting_focus_root_closes_editor_with_focus_root_changed() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let child = g.add_node(card(260.0, 100.0, 100.0, 60.0).with_branch_parent(root, 0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);
    engine.set_focus_root(&store, Some(root));
    engine.begin_edit(child);
    assert_eq!(engine.editing_node(), Some(child));

    // Remotely hide `root` while keeping `child` visible once focus drops to None.
    let receipt = applied(
        store
            .try_remote_transaction_receipt(|tx| {
                tx.set_node_hidden(root, true)?;
                Ok::<(), StoreError>(())
            })
            .expect("remote hide root"),
    );
    let fx = engine.sync_remote_receipt(&store, &receipt);
    assert_eq!(engine.view().focus_root(), None);
    assert_eq!(engine.editing_node(), None);
    assert!(
        fx.events.iter().any(|ev| matches!(
            ev,
            CanvasEvent::EditingNodeChanged {
                previous: Some(id),
                current: None,
                reason: EditEndReason::FocusRootChanged
            } if *id == child
        )),
        "expected FocusRootChanged close event, got {:?}",
        fx.events
    );
}

// R3 #8: handle_paste cancels active gesture on read-only target and refreshes emphasis on paste.
#[test]
fn r3_handle_paste_read_only_cancels_gesture_and_refreshes_emphasis() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let b = g.add_node(card(360.0, 100.0, 100.0, 60.0));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    engine.set_emphasis_mode(EmphasisMode::SelectionNeighborhood { hops: 1 });
    frame(&mut engine, &store);

    // 8a. Copy `a`, paste via handle_paste -> selection moves to pasted node and emphasis updates
    // immediately (starting optical dim transition on previously primary `a` without waiting for begin_frame).
    engine.select_node(&store, Some(a));
    frame(&mut engine, &store);
    engine.copy_selection(&mut store);
    let fx = engine.handle_paste(&mut store, None, false, |_, _| PasteOutcome::Unhandled);
    assert!(matches!(
        fx.last_apply_outcome(),
        Some(ApplyOutcome::Applied(_))
    ));
    let pasted = *engine.view().selection().nodes.iter().next().unwrap();
    assert_ne!(pasted, a);
    assert!(
        engine.tick_breakdown().optical_animation,
        "handle_paste must call refresh_emphasis so optical transition starts immediately"
    );
    let reach = engine
        .view()
        .resolve_emphasis(&store)
        .expect("active emphasis");
    assert_eq!(reach.node_emphasis(pasted), NodeEmphasis::Highlighted);
    assert_eq!(reach.node_emphasis(a), NodeEmphasis::Dimmed);
    assert_eq!(reach.node_emphasis(b), NodeEmphasis::Dimmed);

    // 8b. Start active drag, switch to read-only, call handle_paste -> gesture cancelled + ReadOnly.
    frame(&mut engine, &store);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(130.0, 130.0)),
        focused_ctx(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(160.0, 150.0)),
        focused_ctx(),
    );
    assert!(engine.has_active_gesture());
    store.set_policy(GraphPolicy::read_only());
    let fx = engine.handle_paste(&mut store, None, false, |_, _| PasteOutcome::Unhandled);
    assert!(!engine.has_active_gesture());
    assert_eq!(fx.capture, PointerCaptureEffect::Release);
    assert!(matches!(
        fx.last_apply_outcome(),
        Some(ApplyOutcome::Rejected(CommitError::ReadOnly))
    ));
}

// R3 #9: reconcile_active_gesture_after_sync preserves unarmed clicks on empty EdgeLabel slots.
#[test]
fn r3_remote_sync_preserves_unarmed_click_on_empty_edge_label_slot() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let b = g.add_node(card(440.0, 100.0, 100.0, 60.0));
    let other = g.add_node(card(100.0, 320.0, 100.0, 60.0));
    let e = g.add_edge(Edge::between_nodes(a, b)); // unlabeled
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.scene.include_unlabeled_edge_labels = true;
    let mut engine = CanvasEngine::new(profile);
    let mut f = frame(&mut engine, &store);
    let label_pos = f
        .edge_labels()
        .iter()
        .find(|l| l.edge == e && l.label_index == 0)
        .expect("empty label slot")
        .screen_pos;
    let rect = ViewRect::new(
        ViewPoint::new(label_pos.x - 24.0, label_pos.y - 12.0),
        ViewSize::new(48.0, 24.0),
    );
    let mut hits = engine.take_frame_hits_scratch();
    hits.push_label(e, 0, Some(rect));
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f, &mut hits),
        PublishHitsOutcome::Published
    );

    // Press on empty label slot 0 (unarmed click).
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    assert!(engine.has_active_gesture());

    // Unrelated remote edit moves `other`.
    let receipt = applied(
        store
            .apply_remote_changes(&[GraphChange::MoveNodes(vec![(
                other,
                CanvasPoint::new(120.0, 340.0),
            )])])
            .expect("remote move"),
    );
    engine.sync_remote_receipt(&store, &receipt);
    assert!(
        engine.has_active_gesture(),
        "unarmed click on empty EdgeLabel slot should survive unrelated remote sync"
    );
}

// R3 #10: walk_corner_safe_chord_back checks sharp corners immediately even at moved == 0.
#[test]
fn r3_marker_chord_back_stops_at_sharp_corner_even_at_zero_moved() {
    // L-shaped polyline: horizontal stub (0,0)->(20,0), then 90-degree vertical leg (20,0)->(20,100).
    let segments = [
        (ViewPoint::new(0.0, 0.0), ViewPoint::new(20.0, 0.0), 20.0),
        (
            ViewPoint::new(20.0, 0.0),
            ViewPoint::new(20.0, 100.0),
            100.0,
        ),
    ];
    let metrics = marker_metrics(EdgeMarkerKind::ArrowClosed, 1.0, 1.0);

    // End marker with tip exactly at the corner (dist = 20.0): walking backward along stub stays axial,
    // while start marker with tip at dist = 20.0 (on segment 0 end, turning 90 deg onto segment 1)
    // must NOT tilt along the vertical segment!
    let pose_start = sample_polyline_marker_pose(&segments, 0.0, 120.0, 20.0, true, metrics)
        .expect("start pose at corner");
    assert!(
        (pose_start.direction.x - 0.0).abs() < 1e-4
            && (pose_start.direction.y - (-1.0)).abs() < 1e-4
            || (pose_start.direction.x - (-1.0)).abs() < 1e-4
                && pose_start.direction.y.abs() < 1e-4,
        "start marker at exact 90-degree corner tilted diagonally: {:?}",
        pose_start.direction
    );

    // Reversed case: vertical leg (0,0)->(0,100), then 90-degree stub (0,100)->(20,100),
    // with `exact_at_tip` / analytic tangent orthogonal to the adjacent segment at the vertex.
    let rev_segments = [
        (ViewPoint::new(0.0, 0.0), ViewPoint::new(0.0, 100.0), 100.0),
        (
            ViewPoint::new(0.0, 100.0),
            ViewPoint::new(20.0, 100.0),
            20.0,
        ),
    ];
    let pose_end = sample_polyline_marker_pose_with_tangent(
        &rev_segments,
        0.0,
        120.0,
        100.0,
        false,
        metrics,
        Some(ViewPoint::new(1.0, 0.0)),
    )
    .expect("end pose at corner");
    assert!(
        pose_end.direction.x.abs() < 1e-4 || pose_end.direction.y.abs() < 1e-4,
        "end marker at exact 90-degree corner tilted diagonally: {:?}",
        pose_end.direction
    );
}

// R3 #11: apply_projected_scope_extras while ProjectedView is inactive preserves derived routes
// and refreshes nested container hulls once ProjectedView is activated.
#[test]
fn r3_projected_scope_extras_before_projected_view_preserve_routes_and_nested_hulls() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(10.0, 10.0, 40.0, 40.0));
    let outer = g.add_node(container(100.0, 100.0, 400.0, 300.0));
    let inner = g.add_node(container(120.0, 120.0, 160.0, 120.0).with_container(outer));
    let leaf = g.add_node(card(140.0, 140.0, 80.0, 50.0).with_container(inner));
    let ext = g.add_node(card(680.0, 140.0, 100.0, 60.0));
    let edge = g.add_edge(Edge::between_nodes(outer, ext));
    let store = GraphStore::new(g);

    // Start in Document mode (projected_view_active == false).
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);

    let proj_outer = CanvasRect::new(CanvasPoint::new(80.0, 80.0), CanvasSize::new(460.0, 340.0));
    let proj_inner = CanvasRect::new(
        CanvasPoint::new(110.0, 110.0),
        CanvasSize::new(220.0, 180.0),
    );
    let route = DerivedEdgeRoute::new(edge, vec![CanvasPoint::new(600.0, 220.0)]);
    engine.apply_projected_scope_patch(
        &store,
        root,
        [(leaf, CanvasPoint::new(130.0, 130.0))],
        [(outer, proj_outer), (inner, proj_inner)],
        [route],
        true,
        false,
    );
    assert!(!engine.has_active_derived_route(edge));

    // Now activate ProjectedView: the derived route stamped against projected container bounds
    // must become active (not pruned), and outer's projected hull must reflect inner's projected rect.
    assert!(engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView));
    assert!(
        engine.has_active_derived_route(edge),
        "scope-owned derived route incident to projected container must survive activating ProjectedView"
    );
    assert_eq!(engine.view().node_rect(&store, outer), Some(proj_outer));
    assert_eq!(engine.view().node_rect(&store, inner), Some(proj_inner));
    let outer_hull = engine
        .view()
        .container_hull(outer)
        .expect("outer projected hull should refresh on ProjectedView activation");
    // Padding between proj_outer (80,80..540,420) and proj_inner (110,110..330,290) is 30 px.
    assert!(
        outer_hull.bounds().left() <= proj_inner.left() - 29.0
            && outer_hull.bounds().top() <= proj_inner.top() - 29.0,
        "outer hull did not reflect nested projected container bounds: {:?}",
        outer_hull.bounds()
    );
}

// R3 #12: Bezier { center: Some(_) } C1 two-segment fallback stays inside coarse_edge_bounds
// across curvature 0.0..5.0 and tiny/zero/large spans.
#[test]
fn r3_bezier_c1_fallback_stays_inside_coarse_edge_bounds() {
    for curvature in [0.0_f32, 0.25, 0.5, 2.0, 5.0] {
        for (dst_pos, mid) in [
            // Zero/tiny span where min 8 px handle exceeds span.
            (
                CanvasPoint::new(100.0, 100.0),
                CanvasPoint::new(100.0, 100.0),
            ),
            (
                CanvasPoint::new(101.0, 100.0),
                CanvasPoint::new(98.0, 100.0),
            ),
            // Inverted center behind Right->Left ports forcing C1 two-segment fallback.
            (
                CanvasPoint::new(260.0, 100.0),
                CanvasPoint::new(40.0, 140.0),
            ),
            (
                CanvasPoint::new(800.0, 400.0),
                CanvasPoint::new(-120.0, 620.0),
            ),
        ] {
            let mut g: Graph = Graph::new();
            let a = g.add_node(card(100.0, 100.0, 1.0, 1.0));
            let b = g.add_node(card(dst_pos.x, dst_pos.y, 1.0, 1.0));
            let route = EdgeRoute::Bezier {
                curvature,
                center: Some(mid),
            };
            let e = g.add_edge(
                Edge::with_anchors(
                    a,
                    EdgeAnchor::side(HandlePosition::Right),
                    b,
                    EdgeAnchor::side(HandlePosition::Left),
                    (),
                )
                .with_route(route),
            );
            let store = GraphStore::new(g);
            let mut view = CanvasView::new();
            view.sync_graph(&store);
            // Resolve via exact solver to inspect actual curve & control bounds.
            let facts = store.edge(e).unwrap();
            let exact = view.resolve_edge_with_route(&store, &facts, route).unwrap();
            // Query via dirty spatial index at every extreme point of the exact control hull
            // (a small query box around each corner of `exact.bounds` must find the dirty edge!).
            let corners = [
                exact.bounds.origin,
                CanvasPoint::new(exact.bounds.right(), exact.bounds.top()),
                CanvasPoint::new(exact.bounds.right(), exact.bounds.bottom()),
                CanvasPoint::new(exact.bounds.left(), exact.bounds.bottom()),
            ];
            for corner in corners {
                let probe = CanvasRect::new(
                    CanvasPoint::new(corner.x - 1.0, corner.y - 1.0),
                    CanvasSize::new(2.0, 2.0),
                );
                let mut probe_view = CanvasView::new();
                probe_view.sync_graph(&store);
                let found = probe_view.edges_in_rect(&store, probe);
                assert!(
                    found.contains(&e)
                        || probe_view
                            .cached_edge_route(e)
                            .is_some_and(|r| r.bounds.intersects(probe)),
                    "Bezier C1 fallback escaped coarse_edge_bounds for curvature={curvature}, dst={dst_pos:?}, mid={mid:?}, corner={corner:?}, exact.bounds={:?}",
                    exact.bounds
                );
            }
        }
    }
}

// R3 #13: EdgeLabelPass::prepare_candidates_with_attach highlights attach targets for
// edges whose shafts are offscreen while their labels are rendered via offscreen_labels.
#[test]
fn r3_edge_label_pass_highlights_attach_target_for_offscreen_shaft_label() {
    let mut g: Graph = Graph::new();
    // Place a straight horizontal edge at y = -70 (outside the 32 px shaft line query, but
    // inside EDGE_LABEL_OVERSCAN_PX) so its shaft is excluded from `frame.edge_plan` while its
    // label pill is included via `offscreen_labels` and clamped/published inside the viewport.
    let a = g.add_node(card(100.0, -100.0, 100.0, 60.0));
    let b = g.add_node(card(700.0, -100.0, 100.0, 60.0));
    let e = g.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::Straight)
            .with_label("offscreen-shaft"),
    );
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.drop.edge_drop_mode = EdgeDropMode::AttachOnLabelSpliceOnWire;
    let mut engine = CanvasEngine::new(profile);
    let mut f0 = frame(&mut engine, &store);
    // Shaft is offscreen (not in edge_plan), while label is present in edge_labels!
    assert!(
        f0.edge_plan
            .resting_edges
            .iter()
            .chain(&f0.edge_plan.elevated_edges)
            .all(|item| item.authored_edge() != Some(e)),
        "expected offscreen shaft for this test"
    );
    let label_item = f0
        .edge_labels()
        .iter()
        .find(|l| l.edge == e && l.label_index == 0)
        .expect("label visible via offscreen_labels");
    // Host clamps the measured pill into the top of the viewport.
    let clamped_rect = ViewRect::new(
        ViewPoint::new(label_item.screen_pos.x - 30.0, 4.0),
        ViewSize::new(60.0, 28.0),
    );
    let mut hits = engine.take_frame_hits_scratch();
    hits.push_label(e, 0, Some(clamped_rect));
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f0, &mut hits),
        PublishHitsOutcome::Published
    );
    let drop_pt = clamped_rect.center().unwrap();
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "chip".into(),
            sample: pointer(drop_pt.x, drop_pt.y),
        }),
        InputContext::default(),
    );
    let f = frame(&mut engine, &store);
    let mut pass = EdgeLabelPass::default();
    let mut scratch = EdgeLabelPassScratch::default();
    let (attach_target, _) = pass.prepare_candidates_with_attach(
        &f,
        &store,
        &CanvasChromeStyle::gpui_defaults(),
        &mut scratch,
    );
    assert_eq!(attach_target, Some((e, 0)));
    assert!(pass.is_attach_target(0));
}

// R3 #14: Stale container IDs are pruned from projected_scopes on cold sync and when
// `is_container` flips from `true` to `false`.
#[test]
fn r3_projected_scopes_prune_stale_container_rects_on_cold_sync_and_demotion() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(20.0, 20.0, 40.0, 40.0));
    let cont = g.add_node(container(100.0, 100.0, 240.0, 180.0));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    let projected = CanvasRect::new(
        CanvasPoint::new(140.0, 140.0),
        CanvasSize::new(300.0, 220.0),
    );
    engine.apply_projected_scope_patch(&store, root, [], [(cont, projected)], [], true, false);
    assert_eq!(
        engine.view().view_container_rect_overrides().get(&cont),
        Some(&projected)
    );

    // 14a. Cold profile reset + deletion before cold sync prunes stale container_rects.
    engine.reset_profile_preserving_view(profile);
    store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Delete {
        nodes: vec![cont],
        edges: Vec::new(),
    }]));
    engine.sync(&store);
    assert!(engine.view().view_container_rect_overrides().is_empty());

    // 14b. Demoting is_container: true -> false removes cont from projected_scopes[*].container_rects.
    let mut g2: Graph = Graph::new();
    let r2 = g2.add_node(card(20.0, 20.0, 40.0, 40.0));
    let c2 = g2.add_node(container(100.0, 100.0, 240.0, 180.0));
    let mut engine2 = CanvasEngine::new(profile);
    engine2.apply_projected_scope_patch(&g2, r2, [], [(c2, projected)], [], true, false);
    assert!(
        engine2
            .view()
            .view_container_rect_overrides()
            .contains_key(&c2)
    );
    // Demote container -> normal card and sync.
    g2.nodes.get_mut(&c2).unwrap().is_container = false;
    engine2.sync(&g2);
    assert!(
        !engine2
            .view()
            .view_container_rect_overrides()
            .contains_key(&c2)
    );
    // Toggling ProjectedView off and back on must not resurrect the stale rect.
    engine2.set_layout_coordinate_policy(LayoutCoordinatePolicy::PersistentDocument);
    engine2.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
    assert!(
        !engine2
            .view()
            .view_container_rect_overrides()
            .contains_key(&c2)
    );
}

// R3 #15: forget_overrides removes empty root maps from view_layout_overrides.
#[test]
fn r3_forget_overrides_prunes_empty_root_maps() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(100.0, 100.0, 100.0, 60.0));
    let child = g.add_node(card(260.0, 100.0, 100.0, 60.0));
    let mut store = GraphStore::new(g);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.set_view_layout_overrides(root, [(child, CanvasPoint::new(320.0, 140.0))]);
    assert!(view.view_layout_overrides().contains_key(&root));

    let receipt = applied(
        store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Delete {
            nodes: vec![child],
            edges: Vec::new(),
        }])),
    );
    view.sync_delta(&store, &receipt.delta);
    assert!(
        !view.view_layout_overrides().contains_key(&root),
        "empty root map should be pruned from view_layout_overrides"
    );
}

// R3 #16: HitPlan::build sanitizes negative and NaN handle_hit_radius_px for branch handles.
#[test]
fn r3_hit_plan_sanitizes_invalid_handle_hit_radius_for_branch_handle() {
    for bad_radius in [-12.0_f32, f32::NAN, 0.0] {
        let mut g: Graph = Graph::new();
        let parent = g.add_node(card(100.0, 200.0, 100.0, 60.0));
        let child = g.add_node(card(360.0, 200.0, 100.0, 60.0).with_branch_parent(parent, 0));
        let store = GraphStore::new(g);
        let mut profile = CanvasProfile::default();
        profile.scene.structural_connectors = StructuralConnectorMode::DerivedFromBranchHierarchy {
            route: EdgeRoute::mindmap_branch(),
            attachment: BranchAttachment::default(),
        };
        profile.scene.handle_hit_radius_px = bad_radius;
        profile.scene.show_reconnect_knobs = true;
        let mut engine = CanvasEngine::new(profile);
        engine.set_selection(
            &store,
            Selection {
                structural_branches: [child].into_iter().collect(),
                ..Selection::default()
            },
        );
        let f = frame(&mut engine, &store);
        let route = engine.view().structural_route(child).expect("branch route");
        let start = route.flattened.segments.first().unwrap().from;
        let screen = f.viewport.screen_point_for_canvas(start).unwrap();
        let detail = f.hit_plan.pick_detail(engine.view(), &store, screen);
        assert_eq!(
            detail.part,
            CanvasPart::BranchReconnectKnob(child),
            "invalid handle_hit_radius_px={bad_radius} broke branch handle hit testing"
        );
    }
}

// R3 #17: Guarded UndoOp::Connect undo does not resurrect evicted edges after remote delete.
#[test]
fn r3_guarded_undo_connect_does_not_resurrect_evicted_edge_after_remote_delete() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(0.0, 0.0, 100.0, 60.0));
    let b = g.add_node(card(200.0, 0.0, 100.0, 60.0));
    let c = g.add_node(card(400.0, 0.0, 100.0, 60.0));
    let p_a = g.add_port(Port::new(a, "out", PortDirection::Out));
    let p_b = g.add_port(Port::new(b, "out", PortDirection::Out));
    let p_c = g.add_port(Port::new(c, "in", PortDirection::In).with_capacity(PortCapacity::Single));
    let e1 = g.add_edge(Edge::between_ports(a, p_a, c, p_c));
    let mut store = GraphStore::new(g)
        .with_policy(GraphPolicy::default().with_replace_on_single_capacity(true));

    // Local connect evicts e1 and adds e2.
    let r_connect =
        applied(
            store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Connect {
                source: b,
                source_anchor: EdgeAnchor::port(p_b),
                target: c,
                target_anchor: EdgeAnchor::port(p_c),
                kind: EdgeKind::Flow,
            }])),
        );
    let e2 = r_connect.delta.added_edges[0];
    assert!(store.edge(e1).is_none());
    assert!(store.edge(e2).is_some());

    // Remote peer deletes e2.
    let _ = applied(
        store
            .apply_remote_changes(&[GraphChange::Disconnect(e2)])
            .expect("remote disconnect"),
    );
    assert!(store.edge(e2).is_none());

    // Local undo must conflict instead of resurrecting e1!
    assert_eq!(
        store.undo_outcome(),
        UndoOutcome::Empty {
            skipped_conflicted: 1
        }
    );
    assert!(
        store.edge(e1).is_none(),
        "evicted edge e1 must not be resurrected after e2 was remotely deleted"
    );
}

// R3 #18: replace_on_single_capacity refuses to evict non-deletable and hidden edges.
#[test]
fn r3_replace_on_single_capacity_rejects_non_deletable_and_hidden_edges() {
    for (hidden, deletable) in [(false, Some(false)), (true, None)] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(0.0, 0.0, 100.0, 60.0));
        let b = g.add_node(card(200.0, 0.0, 100.0, 60.0));
        let c = g.add_node(card(400.0, 0.0, 100.0, 60.0));
        let p_a = g.add_port(Port::new(a, "out", PortDirection::Out));
        let p_b = g.add_port(Port::new(b, "out", PortDirection::Out));
        let p_c =
            g.add_port(Port::new(c, "in", PortDirection::In).with_capacity(PortCapacity::Single));
        let mut existing = Edge::between_ports(a, p_a, c, p_c);
        existing.hidden = hidden;
        existing.deletable = deletable;
        let e1 = g.add_edge(existing);
        let mut store = GraphStore::new(g)
            .with_policy(GraphPolicy::default().with_replace_on_single_capacity(true));

        let decision = evaluate_connection(
            &store,
            &store.policy(),
            ConnectionEndpoint::port(b, p_b),
            ConnectionEndpoint::port(c, p_c),
            EdgeKind::Flow,
            None,
            None,
        );
        assert_eq!(
            decision,
            ConnectionDecision::Rejected(ConnectionRejection::CapacityExceeded(p_c))
        );
        let outcome = store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Connect {
            source: b,
            source_anchor: EdgeAnchor::port(p_b),
            target: c,
            target_anchor: EdgeAnchor::port(p_c),
            kind: EdgeKind::Flow,
        }]));
        assert!(matches!(
            outcome,
            ApplyOutcome::Rejected(CommitError::ConnectionRejected(
                ConnectionRejection::CapacityExceeded(port)
            )) if port == p_c
        ));
        assert!(store.edge(e1).is_some());
    }
}

// R3 #19: Loose-mode splice backtracks when validate_custom_connection rejects the remaining
// out_anchor, and falls back to structural selection to surface Custom rejection if none work.
#[test]
fn r3_loose_splice_backtracks_for_custom_validator_and_preserves_custom_error() {
    let make_store = |allow_p1_out: bool| {
        let mut g: Graph = Graph::new();
        let src = g.add_node(card(0.0, 0.0, 100.0, 60.0));
        let dst = g.add_node(card(500.0, 0.0, 100.0, 60.0));
        let mid = g.add_node(card(250.0, 0.0, 100.0, 60.0));
        let p_src = g.add_port(Port::new(src, "out", PortDirection::Out));
        let p_dst = g.add_port(Port::new(dst, "in", PortDirection::In));
        // Two Single-capacity ports on `mid`: p1 has lower ID than p2.
        let p1 =
            g.add_port(Port::new(mid, "p1", PortDirection::In).with_capacity(PortCapacity::Single));
        let p2 =
            g.add_port(Port::new(mid, "p2", PortDirection::In).with_capacity(PortCapacity::Single));
        let edge = g.add_edge(Edge::between_ports(src, p_src, dst, p_dst));
        let policy = GraphPolicy::default().with_connection_mode(ConnectionMode::Loose);
        let store = GraphStore::new(g)
            .with_policy(policy)
            .with_connection_validator(move |_graph, from, to, _kind| {
                // Reject `p2 -> dst` always; allow `p1 -> dst` iff `allow_p1_out`.
                if from.anchor == EdgeAnchor::port(p2) && to.anchor == EdgeAnchor::port(p_dst) {
                    return Err("p2 cannot feed dst".into());
                }
                if !allow_p1_out
                    && from.anchor == EdgeAnchor::port(p1)
                    && to.anchor == EdgeAnchor::port(p_dst)
                {
                    return Err("p1 cannot feed dst".into());
                }
                Ok(())
            });
        (store, mid, edge, p1, p2, p_src, p_dst)
    };

    // 19a. Backtracking succeeds: picks (in: p2, out: p1) instead of failing on (in: p1, out: p2).
    let (mut store, mid, edge, p1, p2, p_src, p_dst) = make_store(true);
    let preview = DropPreview::new(
        DropIntent::SpliceEdge {
            edge,
            canvas_pos: CanvasPoint::new(250.0, 30.0),
        },
        None,
        Some(CanvasRect::new(
            CanvasPoint::new(200.0, 0.0),
            CanvasSize::new(100.0, 60.0),
        )),
    );
    let request = DropRequest::new(
        preview,
        vec![mid],
        vec![mid],
        CanvasPoint::default(),
        CanvasPoint::default(),
        None,
        ChangeBatch::new(vec![]).with_geometry_stamp(DocumentStamp::of(&store)),
    );
    let outcome = commit_resolved_splice_drop(
        &mut store,
        request,
        SpliceAnchorPolicy::AutoCompatible,
        |_, _, _| true,
    );
    let DropCommitOutcome::Committed {
        receipt,
        semantic_completed: true,
    } = outcome
    else {
        panic!("expected committed splice after backtracking, got {outcome:?}");
    };
    assert_eq!(receipt.delta.added_edges.len(), 2);
    let mut incoming_anchor = None;
    let mut outgoing_anchor = None;
    for id in receipt.delta.added_edges {
        let e = store.edge(id).unwrap();
        if e.source_anchor == EdgeAnchor::port(p_src) {
            incoming_anchor = Some(e.target_anchor);
        }
        if e.target_anchor == EdgeAnchor::port(p_dst) {
            outgoing_anchor = Some(e.source_anchor);
        }
    }
    assert_eq!(incoming_anchor, Some(EdgeAnchor::port(p2)));
    assert_eq!(outgoing_anchor, Some(EdgeAnchor::port(p1)));

    // 19b. When neither port is validator-accepted for out, falls back to structural search and
    // surfaces ConnectionRejection::Custom instead of NoSplicePorts.
    let (mut store, mid, edge, _, _, _, _) = make_store(false);
    let preview = DropPreview::new(
        DropIntent::SpliceEdge {
            edge,
            canvas_pos: CanvasPoint::new(250.0, 30.0),
        },
        None,
        Some(CanvasRect::new(
            CanvasPoint::new(200.0, 0.0),
            CanvasSize::new(100.0, 60.0),
        )),
    );
    let request = DropRequest::new(
        preview,
        vec![mid],
        vec![mid],
        CanvasPoint::default(),
        CanvasPoint::default(),
        None,
        ChangeBatch::new(vec![]).with_geometry_stamp(DocumentStamp::of(&store)),
    );
    let outcome = commit_resolved_splice_drop(
        &mut store,
        request,
        SpliceAnchorPolicy::AutoCompatible,
        |_, _, _| true,
    );
    assert!(
        matches!(
            outcome,
            DropCommitOutcome::Rejected(CommitError::ConnectionRejected(
                ConnectionRejection::Custom(_)
            ))
        ),
        "expected Custom rejection when no port passes validator, got {outcome:?}"
    );
}

// R3 #20: KeymapOverrides::resolve_with is public and enforces override, composition,
// SpacePan release, and repeat filtering rules.
#[test]
fn r3_keymap_overrides_resolve_with_is_public_and_honors_rules() {
    let base = InputBindings::default();
    let mut overrides = KeymapOverrides::default();
    let key_a = KeySample::new(LogicalKey::Char('a'), ModifiersState::default());
    overrides.bind(
        KeyChord::new(LogicalKey::Char('a'), ModifiersState::default()),
        KeyBinding::Action(CanvasKeyAction::SelectAll),
    );

    // Inherit consults pane overrides.
    assert_eq!(
        overrides.resolve_with(base, key_a, KeyBindingOverride::Inherit),
        Some(KeyBinding::Action(CanvasKeyAction::SelectAll))
    );
    // Host Unbound suppresses pane override and base.
    assert_eq!(
        overrides.resolve_with(base, key_a, KeyBindingOverride::Unbound),
        None
    );
    // Composing suppresses even explicit host Bind.
    assert_eq!(
        overrides.resolve_with(
            base,
            key_a.with_composing(true),
            KeyBindingOverride::Bind(KeyBinding::Shortcut(HostShortcut::Undo)),
        ),
        None
    );
    // Non-repeatable binding (Paste) ignores repeat; repeatable binding (Undo) accepts repeat.
    assert_eq!(
        overrides.resolve_with(
            base,
            key_a.with_repeat(true),
            KeyBindingOverride::Bind(KeyBinding::Shortcut(HostShortcut::Paste)),
        ),
        None
    );
    assert_eq!(
        overrides.resolve_with(
            base,
            key_a.with_repeat(true),
            KeyBindingOverride::Bind(KeyBinding::Shortcut(HostShortcut::Undo)),
        ),
        Some(KeyBinding::Shortcut(HostShortcut::Undo))
    );
    // SpacePan release resolves on key-up.
    assert_eq!(
        overrides.resolve_with(
            base,
            key_a.with_pressed(false),
            KeyBindingOverride::Bind(KeyBinding::SpacePan(true)),
        ),
        Some(KeyBinding::SpacePan(false))
    );
}

// ---------------------------------------------------------------------------
// Round-4 core audit regression suite (items 1-6)
// ---------------------------------------------------------------------------

// R4 #1a: RightClickOrPan on an EdgeLabel or OffscreenIndicator must NOT emit a stale
// ContextMenuRequested after a remote peer deletes the edge or offscreen node.
#[test]
fn r4_right_click_or_pan_does_not_emit_stale_context_menu_after_remote_delete() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(80.0, 120.0, 100.0, 60.0));
    let b = g.add_node(card(460.0, 120.0, 100.0, 60.0));
    let off = g.add_node(card(2400.0, 200.0, 100.0, 60.0));
    let e = g.add_edge(Edge::between_nodes(a, b).with_label("rel"));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.bindings.pan_button = PanButtons::Right;
    profile.bindings.context_menu = true;
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::Active {
        max_indicators: 8,
        cluster_distance_px: 24.0,
        selected_only: false,
        include_containers: true,
    };
    let mut engine = CanvasEngine::new(profile);

    let mut f = frame(&mut engine, &store);
    let label_pos = f
        .edge_labels()
        .iter()
        .find(|l| l.edge == e)
        .expect("edge label")
        .screen_pos;
    let label_rect = ViewRect::new(
        ViewPoint::new(label_pos.x - 30.0, label_pos.y - 14.0),
        ViewSize::new(60.0, 28.0),
    );
    let ind_rect = f
        .offscreen_indicators()
        .iter()
        .find(|item| item.representative == off)
        .expect("offscreen indicator")
        .screen_rect;
    let mut hits = engine.take_frame_hits_scratch();
    hits.push_label(e, 0, Some(label_rect));
    hits.push_offscreen_indicator(off, ind_rect);
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f, &mut hits),
        PublishHitsOutcome::Published
    );

    // 1. RightClickOrPan on EdgeLabel, then remote peer deletes `e`.
    let r_label = PointerSample::new(
        label_pos,
        PointerButton::Right,
        ModifiersState::default(),
        VIEWPORT,
        1.0,
        1,
    );
    engine.dispatch(&mut store, CanvasInput::PointerDown(r_label), focused_ctx());
    let receipt = applied(
        store
            .apply_remote_changes(&[GraphChange::Disconnect(e)])
            .expect("remote delete edge"),
    );
    engine.sync_remote_receipt(&store, &receipt);
    let up = engine.dispatch(&mut store, CanvasInput::PointerUp(r_label), focused_ctx());
    assert!(
        !up.events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::ContextMenuRequested(_))),
        "RightClickOrPan emitted stale ContextMenuRequested after remote edge delete: {:?}",
        up.events
    );

    // 2. RightClickOrPan on OffscreenIndicator, then remote peer deletes `off`.
    let mut f2 = frame(&mut engine, &store);
    let ind_rect2 = f2
        .offscreen_indicators()
        .iter()
        .find(|item| item.representative == off)
        .expect("offscreen indicator")
        .screen_rect;
    let mut hits2 = engine.take_frame_hits_scratch();
    hits2.push_offscreen_indicator(off, ind_rect2);
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f2, &mut hits2),
        PublishHitsOutcome::Published
    );
    let ind_pt = ind_rect2.center().unwrap();
    let r_ind = PointerSample::new(
        ind_pt,
        PointerButton::Right,
        ModifiersState::default(),
        VIEWPORT,
        2.0,
        1,
    );
    engine.dispatch(&mut store, CanvasInput::PointerDown(r_ind), focused_ctx());
    let receipt2 = applied(
        store
            .apply_remote_changes(&[GraphChange::Delete {
                nodes: vec![off],
                edges: Vec::new(),
            }])
            .expect("remote delete offscreen node"),
    );
    engine.sync_remote_receipt(&store, &receipt2);
    let up2 = engine.dispatch(&mut store, CanvasInput::PointerUp(r_ind), focused_ctx());
    assert!(
        !up2.events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::ContextMenuRequested(_))),
        "RightClickOrPan emitted stale ContextMenuRequested after remote offscreen node delete: {:?}",
        up2.events
    );
}

// R4 #1b: Click (and RightClickOrPan) on an EdgeLabel must NOT fire after remote sync moves
// an endpoint node away (even though delta.dirty_edges is empty).
#[test]
fn r4_edge_label_click_cancelled_when_remote_sync_moves_endpoint_node() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(80.0, 120.0, 100.0, 60.0));
    let b = g.add_node(card(460.0, 120.0, 100.0, 60.0));
    let e = g.add_edge(Edge::between_nodes(a, b).with_label("flow"));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();

    let mut f = frame(&mut engine, &store);
    let label_pos = f
        .edge_labels()
        .iter()
        .find(|l| l.edge == e)
        .expect("edge label")
        .screen_pos;
    let label_rect = ViewRect::new(
        ViewPoint::new(label_pos.x - 30.0, label_pos.y - 14.0),
        ViewSize::new(60.0, 28.0),
    );
    let mut hits = engine.take_frame_hits_scratch();
    hits.push_label(e, 0, Some(label_rect));
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut f, &mut hits),
        PublishHitsOutcome::Published
    );

    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    // Remote peer moves endpoint `a` far away: delta.dirty_edges is empty, while endpoint moved!
    let receipt = applied(
        store
            .apply_remote_changes(&[GraphChange::MoveNodes(vec![(
                a,
                CanvasPoint::new(80.0, 480.0),
            )])])
            .expect("remote move endpoint"),
    );
    assert!(receipt.delta.dirty_edges.is_empty());
    engine.sync_remote_receipt(&store, &receipt);

    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    assert!(
        !up.events.iter().any(|ev| matches!(
            ev,
            CanvasEvent::EdgeLabelClicked { .. } | CanvasEvent::PartClicked { .. }
        )),
        "EdgeLabel click fired after remote endpoint move: {:?}",
        up.events
    );
    assert!(!engine.view().selection().edges.contains(&e));
}

// R4 #1c: Click / Adornment / RightClickOrPan must NOT use stale screen-space fallback after
// camera zoom/pan, viewport resize, or explicit `invalidate_native_hits()` — whether or not
// an inline editor closed on PointerDown.
#[test]
fn r4_pointer_fallback_disarmed_by_invalidate_native_hits_camera_move_and_resize() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(80.0, 80.0, 100.0, 60.0));
    let b = g.add_node(card(460.0, 80.0, 100.0, 60.0));
    let e = g.add_edge(Edge::between_nodes(a, b).with_label("rel"));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.bindings.pan_button = PanButtons::Right;
    profile.bindings.context_menu = true;
    let mut engine = CanvasEngine::new(profile);

    let publish = |engine: &mut CanvasEngine, store: &GraphStore| {
        let mut f = frame(engine, store);
        let label_pos = f
            .edge_labels()
            .iter()
            .find(|l| l.edge == e)
            .unwrap()
            .screen_pos;
        let label_rect = ViewRect::new(
            ViewPoint::new(label_pos.x - 30.0, label_pos.y - 14.0),
            ViewSize::new(60.0, 28.0),
        );
        let b_rect = f
            .foreground_nodes
            .iter()
            .find(|n| n.id == b)
            .unwrap()
            .screen_rect();
        let badge = ViewRect::new(b_rect.origin, ViewSize::new(24.0, 24.0));
        let mut hits = engine.take_frame_hits_scratch();
        hits.push_label(e, 0, Some(label_rect));
        hits.push_adornment(b, 5, badge);
        assert_eq!(
            engine.publish_frame_hits_reusing(&mut f, &mut hits),
            PublishHitsOutcome::Published
        );
        (label_pos, badge.center().unwrap())
    };

    // Case 1: No editor open -> invalidate_native_hits() between PointerDown & PointerUp
    // must NOT fire fallback on Click(EdgeLabel), Adornment, or RightClickOrPan(EdgeLabel).
    let (label_pos, _) = publish(&mut engine, &store);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    engine.invalidate_native_hits();
    let up_label = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    assert!(
        !up_label
            .events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::EdgeLabelClicked { .. })),
        "Click(EdgeLabel) fired stale fallback after invalidate_native_hits: {:?}",
        up_label.events
    );

    let (_, badge_pt) = publish(&mut engine, &store);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(badge_pt.x, badge_pt.y)),
        focused_ctx(),
    );
    engine.invalidate_native_hits();
    let up_adorn = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(badge_pt.x, badge_pt.y)),
        focused_ctx(),
    );
    assert!(
        !up_adorn
            .events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::NodeAdornmentClicked { .. })),
        "Adornment fired stale fallback after invalidate_native_hits: {:?}",
        up_adorn.events
    );

    let (label_pos, _) = publish(&mut engine, &store);
    let rsample = PointerSample::new(
        label_pos,
        PointerButton::Right,
        ModifiersState::default(),
        VIEWPORT,
        2.0,
        1,
    );
    engine.dispatch(&mut store, CanvasInput::PointerDown(rsample), focused_ctx());
    engine.invalidate_native_hits();
    let up_rc = engine.dispatch(&mut store, CanvasInput::PointerUp(rsample), focused_ctx());
    assert!(
        !up_rc.events.iter().any(|ev| matches!(
            ev,
            CanvasEvent::ContextMenuRequested(req) if matches!(req.part, CanvasPart::EdgeLabel { .. })
        )),
        "RightClickOrPan fired stale EdgeLabel fallback after invalidate_native_hits: {:?}",
        up_rc.events
    );

    // Case 2: Editor DID close on PointerDown, THEN camera pans/zooms or viewport resizes
    // before PointerUp -> armed fallback_rect must be disarmed!
    engine.begin_edit(a);
    assert_eq!(engine.editing_node(), Some(a));
    let (label_pos, _) = publish(&mut engine, &store);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    engine.set_viewport(ViewportTransform::new(CanvasPoint::new(120.0, 40.0), 1.5).unwrap());
    let up_cam = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    assert!(
        !up_cam
            .events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::EdgeLabelClicked { .. })),
        "Click(EdgeLabel) fired stale fallback after camera pan/zoom: {:?}",
        up_cam.events
    );

    // Reset camera, dismiss editor by clicking adornment, then resize viewport before PointerUp.
    engine.set_viewport(ViewportTransform::default());
    engine.begin_edit(a);
    let (_, _) = publish(&mut engine, &store);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(badge_pt.x, badge_pt.y)),
        focused_ctx(),
    );
    engine.set_viewport_size(ViewSize::new(1100.0, 720.0));
    let up_resize = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(PointerSample::new(
            badge_pt,
            PointerButton::Left,
            ModifiersState::default(),
            ViewSize::new(1100.0, 720.0),
            3.0,
            1,
        )),
        focused_ctx(),
    );
    assert!(
        !up_resize
            .events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::NodeAdornmentClicked { .. })),
        "Adornment fired stale fallback after viewport resize: {:?}",
        up_resize.events
    );
}

// R4 #2: Marquee intersecting a projected_only container's outer hull AABB without crossing
// its hull polygon or its container bounds must NOT falsely select the container.
#[test]
fn r4_marquee_in_projected_hull_aabb_outside_hull_and_bounds_does_not_select_container() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(10.0, 10.0, 40.0, 40.0));
    let cont = g.add_node(container(100.0, 100.0, 120.0, 100.0));
    let c1 = g.add_node(card(120.0, 120.0, 40.0, 40.0).with_container(cont));
    let c2 = g.add_node(card(320.0, 320.0, 40.0, 40.0).with_container(cont));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    // Container projected bounds cover 100..220 x 100..200 while member c2 sits at 320..360 x 320..360,
    // creating a diagonal capsule hull whose AABB (120..360 x 120..360) covers (280..340, 120..170)
    // even though neither the diagonal hull nor `cont` bounds intersect that region.
    let projected_cont = CanvasRect::new(
        CanvasPoint::new(100.0, 100.0),
        CanvasSize::new(120.0, 100.0),
    );
    engine.apply_projected_scope_patch(
        &store,
        root,
        [
            (c1, CanvasPoint::new(120.0, 120.0)),
            (c2, CanvasPoint::new(320.0, 320.0)),
        ],
        [(cont, projected_cont)],
        [],
        true,
        false,
    );
    frame(&mut engine, &store);
    let hull = engine.view().container_hull(cont).expect("projected hull");
    let marquee_rect = CanvasRect::new(CanvasPoint::new(280.0, 120.0), CanvasSize::new(60.0, 50.0));
    assert!(hull.bounds().intersects(marquee_rect));
    assert!(!projected_cont.intersects(marquee_rect));

    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(280.0, 120.0)),
        focused_ctx(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(340.0, 170.0)),
        focused_ctx(),
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(340.0, 170.0)),
        focused_ctx(),
    );
    assert!(
        !engine.view().selection().nodes.contains(&cont),
        "marquee outside both hull polygon and container bounds falsely selected projected_only container"
    );
}

// R4 #4: Unfolding a container after applying projected scope extras or toggling ProjectedView
// while collapsed must recompute its true projected hull padding in refresh_visibility_edges.
#[test]
fn r4_unfolding_container_recomputes_projected_hull_padding() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(10.0, 10.0, 40.0, 40.0));
    let cont = g.add_node(container(100.0, 100.0, 260.0, 200.0));
    let child = g.add_node(card(140.0, 140.0, 120.0, 80.0).with_container(cont));
    let store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut engine = CanvasEngine::new(profile);
    frame(&mut engine, &store);

    // 1. Collapse container, then apply projected scope patch with 30 px padding around child.
    assert!(engine.set_view_container_collapsed_with_animation(&store, cont, Some(true), false));
    let projected_cont = CanvasRect::new(
        CanvasPoint::new(110.0, 110.0),
        CanvasSize::new(180.0, 140.0),
    );
    engine.apply_projected_scope_patch(
        &store,
        root,
        [(child, CanvasPoint::new(140.0, 140.0))],
        [(cont, projected_cont)],
        [],
        true,
        false,
    );
    assert!(engine.view().container_hull(cont).is_none());

    // 2. Unfold container -> hull must restore true 30 px padding (left <= 111), not stale 0 px.
    assert!(engine.set_view_container_collapsed_with_animation(&store, cont, Some(false), false));
    let hull1 = engine
        .view()
        .container_hull(cont)
        .expect("projected hull after unfold");
    assert!(
        hull1.bounds().left() <= 111.0 && hull1.bounds().top() <= 111.0,
        "unfolded hull kept stale zero padding after patch-while-collapsed: {:?}",
        hull1.bounds()
    );

    // 3. Re-collapse, toggle ProjectedView true -> false -> true while collapsed, then unfold.
    assert!(engine.set_view_container_collapsed_with_animation(&store, cont, Some(true), false));
    assert!(engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::PersistentDocument));
    assert!(engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView));
    assert!(engine.set_view_container_collapsed_with_animation(&store, cont, Some(false), false));
    let hull2 = engine
        .view()
        .container_hull(cont)
        .expect("projected hull after toggle-while-collapsed and unfold");
    assert!(
        hull2.bounds().left() <= 111.0 && hull2.bounds().top() <= 111.0,
        "unfolded hull kept stale zero padding after ProjectedView toggle while collapsed: {:?}",
        hull2.bounds()
    );
}

// R4 #5: Guarded redo of UndoOp::Connect and UndoOp::Reconnect must NOT delete a previously
// evicted edge if a remote peer reconnected that edge elsewhere.
#[test]
fn r4_guarded_redo_connect_and_reconnect_preserve_remotely_reconnected_removed_edge() {
    // (a) UndoOp::Connect
    {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(0.0, 0.0, 80.0, 50.0));
        let b = g.add_node(card(200.0, 0.0, 80.0, 50.0));
        let c = g.add_node(card(400.0, 0.0, 80.0, 50.0));
        let d = g.add_node(card(400.0, 150.0, 80.0, 50.0));
        let p_a = g.add_port(Port::new(a, "out", PortDirection::Out));
        let p_b = g.add_port(Port::new(b, "out", PortDirection::Out));
        let p_c =
            g.add_port(Port::new(c, "in", PortDirection::In).with_capacity(PortCapacity::Single));
        let p_d =
            g.add_port(Port::new(d, "in", PortDirection::In).with_capacity(PortCapacity::Single));
        let e1 = g.add_edge(Edge::between_ports(a, p_a, c, p_c));
        let mut store = GraphStore::new(g)
            .with_policy(GraphPolicy::default().with_replace_on_single_capacity(true));

        // Local Connect evicts e1 and creates e2.
        let r_conn =
            applied(
                store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Connect {
                    source: b,
                    source_anchor: EdgeAnchor::port(p_b),
                    target: c,
                    target_anchor: EdgeAnchor::port(p_c),
                    kind: EdgeKind::Flow,
                }])),
            );
        let e2 = r_conn.delta.added_edges[0];
        assert!(store.edge(e1).is_none());

        // Local undo restores e1 and pushes UndoOp::Connect onto redo_stack.
        assert!(matches!(store.undo_outcome(), UndoOutcome::Applied { .. }));
        assert!(store.edge(e1).is_some());
        assert!(store.edge(e2).is_none());

        // Remote peer reconnects e1 to d:p_d (marks history diverged -> next redo uses guarded path).
        let _ = applied(
            store
                .apply_remote_changes(&[GraphChange::Reconnect {
                    edge: e1,
                    endpoint: EdgeEndpoint::Target,
                    node: d,
                    anchor: EdgeAnchor::port(p_d),
                }])
                .expect("remote reconnect e1"),
        );

        // Guarded redo must conflict instead of deleting remotely-reconnected e1!
        assert_eq!(
            store.redo_outcome(),
            UndoOutcome::Empty {
                skipped_conflicted: 1
            }
        );
        let live_e1 = store
            .edge(e1)
            .expect("remotely-reconnected e1 must survive");
        assert_eq!(live_e1.target, d);
        assert_eq!(live_e1.target_anchor, EdgeAnchor::port(p_d));
    }

    // (b) UndoOp::Reconnect
    {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(0.0, 0.0, 80.0, 50.0));
        let b = g.add_node(card(200.0, 0.0, 80.0, 50.0));
        let c = g.add_node(card(400.0, 0.0, 80.0, 50.0));
        let d = g.add_node(card(400.0, 150.0, 80.0, 50.0));
        let e_node = g.add_node(card(400.0, 300.0, 80.0, 50.0));
        let p_a = g.add_port(Port::new(a, "out", PortDirection::Out));
        let p_b = g.add_port(Port::new(b, "out", PortDirection::Out));
        let p_c =
            g.add_port(Port::new(c, "in", PortDirection::In).with_capacity(PortCapacity::Single));
        let p_d =
            g.add_port(Port::new(d, "in", PortDirection::In).with_capacity(PortCapacity::Single));
        let p_e = g.add_port(
            Port::new(e_node, "in", PortDirection::In).with_capacity(PortCapacity::Single),
        );
        let e1 = g.add_edge(Edge::between_ports(a, p_a, c, p_c));
        let e2 = g.add_edge(Edge::between_ports(b, p_b, d, p_d));
        let mut store = GraphStore::new(g)
            .with_policy(GraphPolicy::default().with_replace_on_single_capacity(true));

        // Local Reconnect moves e2 onto c:p_c, evicting e1.
        let _ =
            applied(
                store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Reconnect {
                    edge: e2,
                    endpoint: EdgeEndpoint::Target,
                    node: c,
                    anchor: EdgeAnchor::port(p_c),
                }])),
            );
        assert!(store.edge(e1).is_none());

        // Local undo restores e1 and moves e2 back to d:p_d.
        assert!(matches!(store.undo_outcome(), UndoOutcome::Applied { .. }));
        assert!(store.edge(e1).is_some());

        // Remote peer reconnects e1 to e_node:p_e.
        let _ = applied(
            store
                .apply_remote_changes(&[GraphChange::Reconnect {
                    edge: e1,
                    endpoint: EdgeEndpoint::Target,
                    node: e_node,
                    anchor: EdgeAnchor::port(p_e),
                }])
                .expect("remote reconnect e1"),
        );

        // Guarded redo must conflict instead of deleting remotely-reconnected e1!
        assert_eq!(
            store.redo_outcome(),
            UndoOutcome::Empty {
                skipped_conflicted: 1
            }
        );
        let live_e1 = store
            .edge(e1)
            .expect("remotely-reconnected e1 must survive");
        assert_eq!(live_e1.target, e_node);
        assert_eq!(live_e1.target_anchor, EdgeAnchor::port(p_e));
    }
}

// R4 #6: EdgeLabelPass::prepare_candidates_with_attach sets attach_target ONLY when
// the target `(edge, slot)` actually appears in `frame.edge_labels()`.
#[test]
fn r4_edge_label_pass_gates_attach_target_on_frame_edge_labels_presence() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 160.0, 100.0, 60.0));
    let b = g.add_node(card(460.0, 160.0, 100.0, 60.0));
    let off_a = g.add_node(card(3200.0, 160.0, 100.0, 60.0));
    let off_b = g.add_node(card(3600.0, 160.0, 100.0, 60.0));
    let e_vis = g.add_edge(Edge::between_nodes(a, b).with_label("visible"));
    let e_off = g.add_edge(Edge::between_nodes(off_a, off_b).with_label("far-offscreen"));
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let mut f = frame(&mut engine, &store);
    assert!(
        f.edge_labels()
            .iter()
            .any(|l| l.edge == e_vis && l.label_index == 0)
    );
    assert!(f.edge_labels().iter().all(|l| l.edge != e_off));

    let mut pass = EdgeLabelPass::default();
    let mut scratch = EdgeLabelPassScratch::default();
    let chrome = CanvasChromeStyle::gpui_defaults();

    // 1. Target edge is absent from frame.edge_labels() -> returns None.
    f.presentation.drop_preview = Some(DropPreview::new(
        DropIntent::AttachToEdge {
            edge: e_off,
            label_slot: Some(0),
            position: CanvasPoint::new(3400.0, 190.0),
            progress: 0.5,
        },
        None,
        None,
    ));
    let (target, _) = pass.prepare_candidates_with_attach(&f, &store, &chrome, &mut scratch);
    assert_eq!(target, None);
    assert_eq!(pass.attach_target(), None);
    assert!(!pass.is_attach_target(0));

    // 2. Target edge exists, but requested label slot (1) is absent from frame.edge_labels() -> None.
    f.presentation.drop_preview = Some(DropPreview::new(
        DropIntent::AttachToEdge {
            edge: e_vis,
            label_slot: Some(1),
            position: CanvasPoint::new(300.0, 190.0),
            progress: 0.5,
        },
        None,
        None,
    ));
    let (target, _) = pass.prepare_candidates_with_attach(&f, &store, &chrome, &mut scratch);
    assert_eq!(target, None);
    assert_eq!(pass.attach_target(), None);

    // 3. Target (e_vis, 0) IS present in frame.edge_labels() -> Some((e_vis, 0)).
    f.presentation.drop_preview = Some(DropPreview::new(
        DropIntent::AttachToEdge {
            edge: e_vis,
            label_slot: Some(0),
            position: CanvasPoint::new(300.0, 190.0),
            progress: 0.5,
        },
        None,
        None,
    ));
    let (target, _) = pass.prepare_candidates_with_attach(&f, &store, &chrome, &mut scratch);
    assert_eq!(target, Some((e_vis, 0)));
    assert_eq!(pass.attach_target(), Some((e_vis, 0)));
    assert!(pass.is_attach_target(0));
}

// R5-A1-P1-1: Structural PointerFallback { rect, stamp: FrameHitStamp } disarms stale fallback
// clicks when layout overrides, spawn animations, derived routes, or safe insets mutate between
// PointerDown (closing inline editor) and PointerUp, while preserving valid editor-dismiss clicks.
#[test]
fn r5_pointer_fallback_bound_to_frame_hit_stamp_across_layout_routes_and_safe_insets() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(80.0, 80.0, 100.0, 60.0));
    let b = g.add_node(card(460.0, 80.0, 100.0, 60.0));
    let e = g.add_edge(Edge::between_nodes(a, b).with_label("rel"));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();

    let publish = |engine: &mut CanvasEngine, store: &GraphStore| {
        let mut f = frame(engine, store);
        let label_pos = f
            .edge_labels()
            .iter()
            .find(|l| l.edge == e)
            .unwrap()
            .screen_pos;
        let label_rect = ViewRect::new(
            ViewPoint::new(label_pos.x - 30.0, label_pos.y - 14.0),
            ViewSize::new(60.0, 28.0),
        );
        let b_rect = f
            .foreground_nodes
            .iter()
            .find(|n| n.id == b)
            .unwrap()
            .screen_rect();
        let badge = ViewRect::new(b_rect.origin, ViewSize::new(24.0, 24.0));
        let mut hits = engine.take_frame_hits_scratch();
        hits.push_label(e, 0, Some(label_rect));
        hits.push_adornment(b, 5, badge);
        assert_eq!(
            engine.publish_frame_hits_reusing(&mut f, &mut hits),
            PublishHitsOutcome::Published
        );
        (label_pos, badge.center().unwrap())
    };

    // Happy path: closing editor by clicking Adornment or EdgeLabel without intervening mutations
    // still fires the respective click event via the matched FrameHitStamp fallback.
    engine.sync(&store);
    engine.begin_edit(a);
    assert_eq!(engine.editing_node(), Some(a));
    let (_, badge_pt) = publish(&mut engine, &store);
    let down = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(badge_pt.x, badge_pt.y)),
        focused_ctx(),
    );
    assert!(down.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::EditingNodeChanged {
            current: None,
            reason: EditEndReason::ClickedOutside,
            ..
        }
    )));
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(badge_pt.x, badge_pt.y)),
        focused_ctx(),
    );
    assert!(
        up.events.iter().any(
            |ev| matches!(ev, CanvasEvent::NodeAdornmentClicked { node, slot: 5 } if *node == b)
        ),
        "expected legitimate NodeAdornmentClicked after editor dismiss, got {:?}",
        up.events
    );

    engine.begin_edit(a);
    assert_eq!(engine.editing_node(), Some(a));
    let (label_pos, _) = publish(&mut engine, &store);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    let up = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(pointer(label_pos.x, label_pos.y)),
        focused_ctx(),
    );
    assert!(
        up.events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::EdgeLabelClicked { edge, label_index: 0, .. } if *edge == e)),
        "expected legitimate EdgeLabelClicked after editor dismiss, got {:?}",
        up.events
    );

    // Intervening mutators that invalidate FrameHitStamp must block stale fallback clicks on BOTH
    // Adornment(b, 5) and EdgeLabel(e, 0).
    enum Mutator {
        LayoutOverride,
        SpawnLayout,
        DerivedRoute,
        SafeInsets,
    }
    for (idx, mutator) in [
        Mutator::LayoutOverride,
        Mutator::SpawnLayout,
        Mutator::DerivedRoute,
        Mutator::SafeInsets,
    ]
    .into_iter()
    .enumerate()
    {
        for click_adornment in [true, false] {
            let mut eng = CanvasEngine::default();
            eng.sync(&store);
            eng.begin_edit(a);
            assert_eq!(eng.editing_node(), Some(a));
            let (label_pos, badge_pt) = publish(&mut eng, &store);
            let pt = if click_adornment { badge_pt } else { label_pos };
            let down = eng.dispatch(
                &mut store,
                CanvasInput::PointerDown(pointer(pt.x, pt.y)),
                focused_ctx(),
            );
            assert!(down.events.iter().any(|ev| matches!(
                ev,
                CanvasEvent::EditingNodeChanged {
                    current: None,
                    reason: EditEndReason::ClickedOutside,
                    ..
                }
            )));
            match mutator {
                Mutator::LayoutOverride => {
                    assert!(eng.set_view_layout_overrides(
                        a,
                        [(b, CanvasPoint::new(460.0, 260.0))],
                        false,
                    ));
                }
                Mutator::SpawnLayout => {
                    eng.spawn_layout_from(&store, a, [b]);
                }
                Mutator::DerivedRoute => {
                    assert!(eng.set_derived_edge_routes(
                        &store,
                        [DerivedEdgeRoute::new(
                            e,
                            vec![
                                CanvasPoint::new(180.0, 110.0),
                                CanvasPoint::new(320.0, 260.0),
                                CanvasPoint::new(460.0, 110.0),
                            ],
                        )],
                    ));
                }
                Mutator::SafeInsets => {
                    assert!(eng.set_safe_insets(ViewInsets::new(24.0, 24.0, 24.0, 24.0)));
                }
            }
            let up = eng.dispatch(
                &mut store,
                CanvasInput::PointerUp(pointer(pt.x, pt.y)),
                focused_ctx(),
            );
            assert!(
                !up.events.iter().any(|ev| matches!(
                    ev,
                    CanvasEvent::NodeAdornmentClicked { .. } | CanvasEvent::EdgeLabelClicked { .. }
                )),
                "mutator #{idx} (adornment={click_adornment}) fired stale fallback click: {:?}",
                up.events
            );
        }
    }
}

// R5-A1-P1-2: Cancelling an active layout animation without changing resting positions (via
// replace_all_resting_overrides or set_view_layout_overrides with animate=false) must bump
// layout_generation so stale mid-flight native hits cannot survive or be reused by ensure_hit_plan.
#[test]
fn r5_cancelling_layout_animation_without_resting_change_invalidates_native_hits() {
    for use_replace_all in [true, false] {
        let mut g: Graph = Graph::new();
        let r = g.add_node(card(80.0, 80.0, 100.0, 60.0));
        let b = g.add_node(card(220.0, 80.0, 100.0, 60.0));
        let e = g.add_edge(Edge::between_nodes(r, b).with_label("rel"));
        let mut store = GraphStore::new(g);
        let mut engine = CanvasEngine::default();
        frame(&mut engine, &store);

        // Start a layout animation moving B from (220, 80) to resting_pos = (520, 280), then tick
        // partially so B is strictly mid-flight.
        let resting_pos = CanvasPoint::new(520.0, 280.0);
        assert!(engine.set_view_layout_overrides(r, [(b, resting_pos)], true));
        engine.tick(&store, 0.03);
        assert!(engine.is_layout_animating());

        // Publish native EdgeLabel and Adornment hits at mid-flight positions.
        let mut mid_frame = frame(&mut engine, &store);
        let mid_b_rect = mid_frame
            .foreground_nodes
            .iter()
            .find(|n| n.id == b)
            .unwrap()
            .screen_rect();
        assert!(
            (mid_b_rect.origin.x - resting_pos.x).abs() > 20.0,
            "expected B to be mid-flight, got {:?}",
            mid_b_rect
        );
        let label_pos = mid_frame
            .edge_labels()
            .iter()
            .find(|l| l.edge == e)
            .unwrap()
            .screen_pos;
        let label_rect = ViewRect::new(
            ViewPoint::new(label_pos.x - 30.0, label_pos.y - 14.0),
            ViewSize::new(60.0, 28.0),
        );
        let badge = ViewRect::new(mid_b_rect.origin, ViewSize::new(24.0, 24.0));
        let mut hits = engine.take_frame_hits_scratch();
        hits.push_label(e, 0, Some(label_rect));
        hits.push_adornment(b, 5, badge);
        assert_eq!(
            engine.publish_frame_hits_reusing(&mut mid_frame, &mut hits),
            PublishHitsOutcome::Published
        );
        assert_eq!(engine.edge_label_bounds(e), Some(label_rect));

        // Snap B instantly to its ALREADY-INSTALLED resting_pos with animate=false.
        let snapped = if use_replace_all {
            engine.replace_all_resting_overrides([(r, [(b, resting_pos)])], false)
        } else {
            engine.set_view_layout_overrides(r, [(b, resting_pos)], false)
        };
        assert!(snapped);
        assert!(!engine.is_layout_animating());
        assert_eq!(
            engine.edge_label_bounds(e),
            None,
            "edge_label_bounds must be None after snapping mid-flight layout animation (replace_all={use_replace_all})"
        );

        // Trigger ensure_hit_plan() via pointer interaction at the old mid-flight badge & label
        // coordinates -> stale mid-flight saved_hits must NOT be reused!
        let badge_pt = badge.center().unwrap();
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(badge_pt.x, badge_pt.y)),
            focused_ctx(),
        );
        let up_badge = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(pointer(badge_pt.x, badge_pt.y)),
            focused_ctx(),
        );
        assert!(
            !up_badge
                .events
                .iter()
                .any(|ev| matches!(ev, CanvasEvent::NodeAdornmentClicked { .. })),
            "ensure_hit_plan reused stale mid-flight adornment hit (replace_all={use_replace_all}): {:?}",
            up_badge.events
        );

        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(label_pos.x, label_pos.y)),
            focused_ctx(),
        );
        let up_label = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(pointer(label_pos.x, label_pos.y)),
            focused_ctx(),
        );
        assert!(
            !up_label
                .events
                .iter()
                .any(|ev| matches!(ev, CanvasEvent::EdgeLabelClicked { .. })),
            "ensure_hit_plan reused stale mid-flight label hit (replace_all={use_replace_all}): {:?}",
            up_label.events
        );
    }
}

// R5 P2 (a): Cancelling 1 LayoutAnimator channel (position or size) while the other channel
// remains active must still bump layout_generation and invalidate stale native hits.
#[test]
fn r5_p2_per_channel_animator_cancellation_bumps_layout_generation() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100.0, 100.0, 120.0, 80.0));
    let b = g.add_node(card(420.0, 100.0, 120.0, 80.0));
    let e = g.add_edge(Edge::between_nodes(a, b).with_label("link"));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    frame(&mut engine, &store);

    let publish_label = |engine: &mut CanvasEngine, store: &GraphStore| {
        let mut f = frame(engine, store);
        let pos = f
            .edge_labels()
            .iter()
            .find(|l| l.edge == e)
            .unwrap()
            .screen_pos;
        let rect = ViewRect::new(
            ViewPoint::new(pos.x - 24.0, pos.y - 12.0),
            ViewSize::new(48.0, 24.0),
        );
        let mut hits = engine.take_frame_hits_scratch();
        hits.push_label(e, 0, Some(rect));
        assert_eq!(
            engine.publish_frame_hits_reusing(&mut f, &mut hits),
            PublishHitsOutcome::Published
        );
        rect
    };

    // Start BOTH position and size animations on node `a`.
    let snap = engine.capture_layout_rect_snapshot(&store);
    engine.command(
        &mut store,
        vec![
            GraphChange::MoveNodes(vec![(a, CanvasPoint::new(220.0, 160.0))]),
            GraphChange::ResizeNode {
                node: a,
                sizing: NodeSizing::fixed(200.0, 130.0),
            },
        ],
    );
    assert!(engine.animate_layout_from_rect_snapshot(&snap, &store));
    engine.tick(&store, 0.03);
    assert!(engine.is_layout_animating());

    // 1. Cancel ONLY the position channel while size remains active -> must bump layout_generation.
    let rect1 = publish_label(&mut engine, &store);
    assert_eq!(engine.edge_label_bounds(e), Some(rect1));
    let mut cancel_pos = FxHashMap::default();
    cancel_pos.insert(a, CanvasPoint::new(f32::NAN, 0.0));
    assert!(!engine.animate_layout_from(&cancel_pos, &store));
    assert!(
        engine.is_layout_animating(),
        "size animation channel must still be active"
    );
    assert_eq!(
        engine.edge_label_bounds(e),
        None,
        "cancelling position channel while size remains active must bump layout_generation"
    );

    // 2. Restart BOTH channels, then cancel ONLY the size channel while position remains active.
    let snap2 = engine.capture_layout_rect_snapshot(&store);
    engine.command(
        &mut store,
        vec![
            GraphChange::MoveNodes(vec![(a, CanvasPoint::new(80.0, 90.0))]),
            GraphChange::ResizeNode {
                node: a,
                sizing: NodeSizing::fixed(110.0, 70.0),
            },
        ],
    );
    assert!(engine.animate_layout_from_rect_snapshot(&snap2, &store));
    engine.tick(&store, 0.03);
    let rect2 = publish_label(&mut engine, &store);
    assert_eq!(engine.edge_label_bounds(e), Some(rect2));
    let mut cancel_size = LayoutSnapshot::default().with_document_key(store.document_key());
    cancel_size.sizes.insert(a, CanvasSize::new(0.0, 0.0));
    assert!(!engine.animate_layout_from_rect_snapshot(&cancel_size, &store));
    assert!(
        engine.is_layout_animating(),
        "position animation channel must still be active"
    );
    assert_eq!(
        engine.edge_label_bounds(e),
        None,
        "cancelling size channel while position remains active must bump layout_generation"
    );
}

// R5 P2 (b): PointerFallback records occluder_rev so installing an occluder or changing minimap
// override between editor-dismiss PointerDown and PointerUp blocks stale fallback clicks, while
// FrameHitStamp / publish_frame_hits remains unaffected by set_occluders.
#[test]
fn r5_p2_pointer_fallback_tracks_occluder_rev_without_affecting_publish_frame_hits() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(80.0, 80.0, 100.0, 60.0));
    let b = g.add_node(card(360.0, 80.0, 100.0, 60.0));
    let e = g.add_edge(Edge::between_nodes(a, b).with_label("edge"));
    let mut store = GraphStore::new(g);

    // First verify publish_frame_hits is unaffected when occluders change after finish_frame.
    {
        let mut engine = CanvasEngine::default();
        let mut f = frame(&mut engine, &store);
        assert!(engine.set_occluders(&[ViewRect::new(
            ViewPoint::new(0.0, 0.0),
            ViewSize::new(40.0, 40.0),
        )]));
        let mut hits = engine.take_frame_hits_scratch();
        hits.push_label(
            e,
            0,
            Some(ViewRect::new(
                ViewPoint::new(220.0, 96.0),
                ViewSize::new(60.0, 24.0),
            )),
        );
        assert_eq!(
            engine.publish_frame_hits_reusing(&mut f, &mut hits),
            PublishHitsOutcome::Published
        );
    }

    // Now verify changing occluders OR minimap override blocks PointerFallback on PointerUp.
    for change_minimap in [false, true] {
        let mut engine = CanvasEngine::default();
        engine.sync(&store);
        engine.begin_edit(a);
        let mut f = frame(&mut engine, &store);
        let b_rect = f
            .foreground_nodes
            .iter()
            .find(|n| n.id == b)
            .unwrap()
            .screen_rect();
        let badge = ViewRect::new(b_rect.origin, ViewSize::new(24.0, 24.0));
        let mut hits = engine.take_frame_hits_scratch();
        hits.push_adornment(b, 3, badge);
        assert_eq!(
            engine.publish_frame_hits_reusing(&mut f, &mut hits),
            PublishHitsOutcome::Published
        );

        let pt = badge.center().unwrap();
        let down = engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(pt.x, pt.y)),
            focused_ctx(),
        );
        assert!(down.events.iter().any(|ev| matches!(
            ev,
            CanvasEvent::EditingNodeChanged {
                current: None,
                reason: EditEndReason::ClickedOutside,
                ..
            }
        )));

        if change_minimap {
            assert!(engine.hide_minimap_override());
        } else {
            assert!(engine.set_occluders(&[ViewRect::new(
                ViewPoint::new(10.0, 10.0),
                ViewSize::new(20.0, 20.0),
            )]));
        }

        let up = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(pointer(pt.x, pt.y)),
            focused_ctx(),
        );
        assert!(
            !up.events
                .iter()
                .any(|ev| matches!(ev, CanvasEvent::NodeAdornmentClicked { .. })),
            "PointerFallback must not fire after occluder_rev changed (minimap={change_minimap}): {:?}",
            up.events
        );
    }
}

// R5 P2 (c): apply_projected_scope_patch with animate=false cancels active layout animations for
// container IDs in both old projected_scopes[scope_root].container_rects and incoming container_rects.
#[test]
fn r5_p2_projected_scope_patch_no_animate_cancels_container_animations() {
    for cancel_via_old_scope in [false, true] {
        let mut g: Graph = Graph::new();
        let scope_root = g.add_node(card(20.0, 400.0, 80.0, 50.0));
        let c = g.add_node(container(80.0, 80.0, 200.0, 140.0));
        let _child = g.add_node(card(110.0, 120.0, 80.0, 50.0).with_container(c));
        let peer = g.add_node(card(600.0, 120.0, 80.0, 50.0));
        let e = g.add_edge(Edge::between_nodes(c, peer).with_label("conn"));
        let store = GraphStore::new(g);

        let mut profile = CanvasProfile::default();
        profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
        let mut engine = CanvasEngine::new(profile);
        frame(&mut engine, &store);

        let target_rect = CanvasRect::new(
            CanvasPoint::new(260.0, 140.0),
            CanvasSize::new(240.0, 170.0),
        );
        let fx_anim = engine.apply_projected_scope_patch(
            &store,
            scope_root,
            [],
            [(c, target_rect)],
            [],
            true,
            true,
        );
        assert!(fx_anim.redraw);
        engine.tick(&store, 0.03);
        assert!(engine.is_layout_animating());

        // Publish native label hit mid-flight.
        let mut mid = frame(&mut engine, &store);
        let pos = mid
            .edge_labels()
            .iter()
            .find(|l| l.edge == e)
            .unwrap()
            .screen_pos;
        let label_rect = ViewRect::new(
            ViewPoint::new(pos.x - 24.0, pos.y - 12.0),
            ViewSize::new(48.0, 24.0),
        );
        let mut hits = engine.take_frame_hits_scratch();
        hits.push_label(e, 0, Some(label_rect));
        assert_eq!(
            engine.publish_frame_hits_reusing(&mut mid, &mut hits),
            PublishHitsOutcome::Published
        );
        assert_eq!(engine.edge_label_bounds(e), Some(label_rect));

        // Re-apply without changing resting rect and with animate=false:
        // - cancel_via_old_scope=false: incoming container_rects names `c` with same rect.
        // - cancel_via_old_scope=true: incoming container_rects is empty with replace_scope=false,
        //   so only old projected_scopes[scope_root].container_rects names `c`.
        let fx_snap = if cancel_via_old_scope {
            engine.apply_projected_scope_patch(&store, scope_root, [], [], [], false, false)
        } else {
            engine.apply_projected_scope_patch(
                &store,
                scope_root,
                [],
                [(c, target_rect)],
                [],
                true,
                false,
            )
        };
        assert!(fx_snap.redraw);
        assert!(
            !engine.is_layout_animating(),
            "container animation must cancel on animate=false (via_old_scope={cancel_via_old_scope})"
        );
        assert_eq!(
            engine.edge_label_bounds(e),
            None,
            "cancelling container animation must bump layout_generation (via_old_scope={cancel_via_old_scope})"
        );
    }
}

// Ergonomics sanity: hide/clear minimap overrides, is_raster_frozen, attach_label_rect, DynamicPath.
#[test]
fn v018_final_ergonomics_minimap_raster_frozen_label_accessor_and_dynamic_path() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(80.0, 120.0, 100.0, 60.0));
    let b = g.add_node(card(380.0, 120.0, 100.0, 60.0));
    let _e = g.add_edge(Edge::between_nodes(a, b).with_label("lbl"));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    let f = frame(&mut engine, &store);

    // Minimap hide / clear overrides return whether state changed.
    assert!(engine.minimap_panel_rect().is_some());
    assert!(engine.hide_minimap_override());
    assert!(!engine.hide_minimap_override());
    assert!(engine.minimap_panel_rect().is_none());
    assert!(engine.clear_minimap_override());
    assert!(!engine.clear_minimap_override());
    assert!(engine.minimap_panel_rect().is_some());

    // is_raster_frozen tracks zooming & camera activity.
    assert!(!engine.is_raster_frozen());
    let wheel = WheelSample::new(
        ViewPoint::new(300.0, 200.0),
        ViewDelta::new(0.0, 120.0),
        ModifiersState::NONE,
        VIEWPORT,
    )
    .with_source(WheelSource::MouseWheel);
    engine.dispatch(
        &mut store,
        CanvasInput::Wheel(wheel),
        InputContext::default(),
    );
    assert!(engine.is_raster_frozen());

    // EdgeLabelPass::attach_label_rect() accessor compiles and mirrors field.
    let pass = EdgeLabelPass::default();
    assert_eq!(pass.attach_label_rect(), pass.attach_label_rect);

    // DynamicPath is publicly re-exported at crate root and scene module.
    fn assert_dynamic_path_type(_: Option<DynamicPath>, _: Option<jellyflow::scene::DynamicPath>) {}
    let dynamic_ref = f
        .edge_plan
        .resting_edges
        .iter()
        .find_map(|item| match item.path {
            EdgePathRef::Dynamic(dp) => Some(dp),
            _ => None,
        });
    assert_dynamic_path_type(dynamic_ref, dynamic_ref);
}

#[test]
fn v018_calm_connection_ux_spatial_default_programmatic_connect_and_body_modifier() {
    use jellyflow::{
        NodeBodyConnectModifier, NodeConnectAnchorMode, Port, PortDirection, TextDragPolicy,
    };

    // 1. spatial_hypertext() defaults to NearestSideOnHover: selecting a card without pointer
    //    proximity emits 0 external dots, and approaching one side illuminates only that side.
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(140.0, 180.0, 140.0, 80.0));
    let b = g.add_node(card(460.0, 180.0, 140.0, 80.0));
    let mut store = GraphStore::new(g);

    let default_profile = CanvasProfile::spatial_hypertext();
    assert_eq!(
        default_profile.connection.node_connect_handle_visibility,
        NodeConnectHandleVisibility::NearestSideOnHover
    );
    let mut engine = CanvasEngine::new(default_profile);
    engine.select_node(&store, Some(a));
    let f_selected = frame(&mut engine, &store);
    assert!(
        f_selected.connect_handles().is_empty(),
        "spatial_hypertext should not pop out 4 handles merely on selection"
    );
    // Hover near right edge of `a` (x=140..280, y=180..260).
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(274.0, 220.0)),
        InputContext::default(),
    );
    let f_near = frame(&mut engine, &store);
    assert_eq!(f_near.connect_handles().len(), 1);
    assert_eq!(f_near.connect_handles()[0].side, HandlePosition::Right);

    // 2. Zero-handle programmatic connection (`show_node_connect_handles = false`):
    //    begin_connect_from_node -> hover target -> click connects; Esc / self-click / empty-click /
    //    read-only / remote delete all behave cleanly.
    assert!(engine.set_show_node_connect_handles(false));
    assert!(!engine.set_show_node_connect_handles(false));
    assert!(frame(&mut engine, &store).connect_handles().is_empty());

    // Starting connect ends active inline edit and sets Crosshair cursor.
    engine.begin_edit(a);
    assert_eq!(engine.editing_node(), Some(a));
    let start_fx = engine.begin_connect_from_node(&store, a, None);
    assert!(engine.is_connecting());
    assert_eq!(engine.editing_node(), None);
    assert_eq!(start_fx.cursor, Some(CursorHint::Crosshair));
    assert!(
        frame(&mut engine, &store).active_connect_handle.is_none(),
        "zero-handle mode must not paint external active handle dot"
    );

    // Clicking source card `a` cancels cleanly without emitting SelfLoop rejection.
    let self_click = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(210.0, 220.0)),
        focused_ctx(),
    );
    assert!(!engine.is_connecting());
    assert!(
        self_click.last_apply_outcome().is_none(),
        "self-click should cancel cleanly without rejection: {:?}",
        self_click.apply_outcomes
    );

    // Clicking empty space cancels under Cancel policy, and emits WireDropped under EmitWireDrop.
    engine.begin_connect_from_node(&store, a, None);
    assert!(engine.is_connecting());
    let empty_cancel = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(360.0, 460.0)),
        focused_ctx(),
    );
    assert!(!engine.is_connecting());
    assert!(
        !empty_cancel
            .events
            .iter()
            .any(|e| matches!(e, CanvasEvent::WireDropped(_)))
    );

    // Connect a -> b via programmatic start + hover + click on b.
    engine.begin_connect_from_node(&store, a, None);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(520.0, 220.0)),
        focused_ctx(),
    );
    assert!(
        engine
            .presentation(&store)
            .connection_preview
            .as_ref()
            .and_then(|p| p.target.as_ref())
            .is_some_and(|(ep, d)| ep.node == b && d.is_allowed())
    );
    let committed = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(520.0, 220.0)),
        focused_ctx(),
    );
    assert!(!engine.is_connecting());
    assert!(matches!(
        committed.last_apply_outcome(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().edges.len(), 1);
    let edge = store.graph().edges.values().next().unwrap();
    assert_eq!((edge.source, edge.target), (a, b));
    assert_eq!(
        edge.source_anchor,
        EdgeAnchor::Floating(jellyflow::FloatingStrategy::NearestSide)
    );

    // Magnetic snap completion & EmitWireDrop on empty canvas click.
    let mut pin_profile = CanvasProfile::spatial_hypertext();
    pin_profile.connection.show_node_connect_handles = false;
    pin_profile.connection.node_connect_anchor_mode = NodeConnectAnchorMode::PinHandleSide;
    pin_profile.connection.empty_wire_drop = EmptyWireDropPolicy::EmitWireDrop;
    let mut pin_engine = CanvasEngine::new(pin_profile);
    let _ = frame(&mut pin_engine, &store);
    pin_engine.begin_connect_from_node(&store, a, Some(HandlePosition::Right));
    // Empty space far from b emits WireDropped.
    let drop_fx = pin_engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(360.0, 480.0)),
        focused_ctx(),
    );
    assert!(!pin_engine.is_connecting());
    assert!(drop_fx.events.iter().any(|e| matches!(
        e,
        CanvasEvent::WireDropped(w)
            if w.from.node == a && w.from.anchor == EdgeAnchor::side(HandlePosition::Right)
    )));

    // Escape cancels programmatic connect cleanly without clearing selection.
    pin_engine.select_node(&store, Some(a));
    pin_engine.begin_connect_from_node(&store, a, None);
    assert!(pin_engine.is_connecting());
    let esc_fx = pin_engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(LogicalKey::Escape, ModifiersState::NONE)),
        focused_ctx(),
    );
    assert!(esc_fx.consumed);
    assert!(!pin_engine.is_connecting());
    assert!(pin_engine.view().selection().nodes.contains(&a));

    // Deleting source node prunes armed connection cleanly on sync.
    pin_engine.begin_connect_from_node(&store, b, None);
    assert!(pin_engine.is_connecting());
    store
        .apply_changes(&[GraphChange::Delete {
            nodes: vec![b],
            edges: Vec::new(),
        }])
        .unwrap();
    let _ = frame(&mut pin_engine, &store);
    assert!(!pin_engine.is_connecting());

    // Read-only rejects begin_connect_from_node with CommitError::ReadOnly.
    store.set_policy(GraphPolicy::default().with_read_only(true));
    let ro_fx = pin_engine.begin_connect_from_node(&store, a, None);
    assert!(!pin_engine.is_connecting());
    assert!(matches!(
        ro_fx.last_apply_outcome(),
        Some(ApplyOutcome::Rejected(CommitError::ReadOnly))
    ));

    // 3. Programmatic port connect (`begin_connect_from_port`) works end-to-end.
    let mut pg: Graph = Graph::new();
    let pn1 = pg.add_node(card(100.0, 160.0, 140.0, 80.0));
    let pn2 = pg.add_node(card(420.0, 160.0, 140.0, 80.0));
    let p_out = pg.add_port(Port::new(pn1, "out", PortDirection::Out));
    let p_in = pg.add_port(Port::new(pn2, "in", PortDirection::In));
    let mut pstore = GraphStore::new(pg);
    let mut pengine = CanvasEngine::new(CanvasProfile::workflow());
    let _ = frame(&mut pengine, &pstore);
    let p_fx = pengine.begin_connect_from_port(&pstore, p_out);
    assert!(pengine.is_connecting());
    assert_eq!(p_fx.cursor, Some(CursorHint::Crosshair));
    let in_pos = pengine
        .viewport()
        .screen_point_for_canvas(pengine.view().port_anchor(&pstore, p_in).unwrap().point)
        .unwrap();
    pengine.dispatch(
        &mut pstore,
        CanvasInput::PointerMove(pointer(in_pos.x, in_pos.y)),
        focused_ctx(),
    );
    let p_done = pengine.dispatch(
        &mut pstore,
        CanvasInput::PointerDown(pointer(in_pos.x, in_pos.y)),
        focused_ctx(),
    );
    assert!(!pengine.is_connecting());
    assert!(matches!(
        p_done.last_apply_outcome(),
        Some(ApplyOutcome::Applied(_))
    ));
    let pedge = pstore.graph().edges.values().next().unwrap();
    assert_eq!(
        (pedge.source_anchor, pedge.target_anchor),
        (EdgeAnchor::Port(p_out), EdgeAnchor::Port(p_in))
    );

    // 4. Opt-in NodeBodyConnectModifier::AltShift connects directly from card body with zero
    //    handles and even over selectable text, without interfering with Alt/Shift or inline edit.
    let mut bg: Graph = Graph::new();
    let ba = bg.add_node(card(120.0, 160.0, 140.0, 80.0));
    let bb = bg.add_node(card(420.0, 160.0, 140.0, 80.0));
    let mut bstore = GraphStore::new(bg);
    let mut bprofile = CanvasProfile::spatial_hypertext();
    bprofile.connection.show_node_connect_handles = false;
    bprofile.connection.node_body_connect_modifier = NodeBodyConnectModifier::AltShift;
    bprofile.text = TextDragPolicy::SelectText;
    let mut bengine = CanvasEngine::new(bprofile);
    let _ = frame(&mut bengine, &bstore);

    let mut alt_shift = ModifiersState::ALT;
    alt_shift.shift = true;
    let mut text_ctx = focused_ctx();
    text_ctx.over_selectable_text = true;

    // Alt alone does NOT trigger AltShift wire connect; it stays normal text press.
    let alt_only = ModifiersState::ALT;
    let mut p_down = pointer(190.0, 200.0);
    p_down.modifiers = alt_only;
    bengine.dispatch(&mut bstore, CanvasInput::PointerDown(p_down), text_ctx);
    assert!(!bengine.is_connecting());

    // Inline editing on `ba` is NEVER hijacked by Alt+Shift.
    bengine.begin_edit(ba);
    p_down.modifiers = alt_shift;
    bengine.dispatch(&mut bstore, CanvasInput::PointerDown(p_down), text_ctx);
    assert!(!bengine.is_connecting());
    bengine.end_edit(
        jellyflow::EditEndReason::Host,
        jellyflow::EndEditFocusPolicy::Preserve,
        false,
    );

    // Alt+Shift short click without drag releases cleanly (DragOnly, no stuck wire).
    bengine.dispatch(&mut bstore, CanvasInput::PointerDown(p_down), text_ctx);
    assert!(bengine.is_connecting());
    bengine.dispatch(&mut bstore, CanvasInput::PointerUp(p_down), text_ctx);
    assert!(!bengine.is_connecting());
    assert!(bstore.graph().edges.is_empty());

    // Alt+Shift drag from ba body onto bb body commits edge cleanly with zero handles!
    bengine.dispatch(&mut bstore, CanvasInput::PointerDown(p_down), text_ctx);
    let mut p_end = pointer(490.0, 200.0);
    p_end.modifiers = alt_shift;
    bengine.dispatch(&mut bstore, CanvasInput::PointerMove(p_end), text_ctx);
    let dragged = bengine.dispatch(&mut bstore, CanvasInput::PointerUp(p_end), text_ctx);
    assert!(!bengine.is_connecting());
    assert!(matches!(
        dragged.last_apply_outcome(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(bstore.graph().edges.len(), 1);
    let bedge = bstore.graph().edges.values().next().unwrap();
    assert_eq!((bedge.source, bedge.target), (ba, bb));
}

#[test]
fn v018_connection_ux_audit_p1_regressions() {
    use jellyflow::{NodeBodyConnectModifier, ToolMode};

    let mut g: Graph = Graph::new();
    let a = g.add_node(card(120.0, 160.0, 140.0, 80.0));
    let _b = g.add_node(card(420.0, 160.0, 140.0, 80.0));
    let mut store = GraphStore::new(g);

    // P1-1: Right-click cancelling ClickArmed with context_menu == true preserves redraw=true.
    let mut p_menu = CanvasProfile::spatial_hypertext();
    p_menu.bindings.context_menu = true;
    let mut engine = CanvasEngine::new(p_menu);
    let _ = frame(&mut engine, &store);
    engine.begin_connect_from_node(&store, a, None);
    let mut right = pointer(300.0, 300.0);
    right.button = PointerButton::Right;
    let menu_fx = engine.dispatch(&mut store, CanvasInput::PointerDown(right), focused_ctx());
    assert!(!engine.is_connecting());
    assert!(
        menu_fx.redraw,
        "cancelling ClickArmed via right-click must keep redraw=true"
    );
    assert!(
        menu_fx
            .events
            .iter()
            .any(|e| matches!(e, CanvasEvent::ContextMenuRequested(_)))
    );

    // P1-2: Hiding connect handles while hovering one clears HitTarget::Connect & Crosshair cursor.
    let mut p_all = CanvasProfile::spatial_hypertext();
    p_all.connection.node_connect_handle_visibility =
        NodeConnectHandleVisibility::HoveredOrSelected;
    let mut h_engine = CanvasEngine::new(p_all);
    h_engine.select_node(&store, Some(a));
    let f0 = frame(&mut h_engine, &store);
    let h = f0.connect_handles()[0];
    let hover_fx = h_engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(h.screen_pos.x, h.screen_pos.y)),
        focused_ctx(),
    );
    assert_eq!(hover_fx.cursor, Some(CursorHint::Crosshair));
    assert!(h_engine.set_show_node_connect_handles(false));
    let f_hidden = frame(&mut h_engine, &store);
    assert_eq!(f_hidden.presentation.hovered_target, HitTarget::Background);
    assert_ne!(f_hidden.presentation.cursor, CursorHint::Crosshair);

    // P1-3: allow_self_loops == true lets ClickArmed self-click commit a -> a.
    store.set_policy(GraphPolicy::default().with_self_loops(true));
    let mut s_engine = CanvasEngine::new(CanvasProfile::spatial_hypertext());
    let _ = frame(&mut s_engine, &store);
    s_engine.begin_connect_from_node(&store, a, None);
    let self_fx = s_engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(pointer(190.0, 200.0)),
        focused_ctx(),
    );
    assert!(!s_engine.is_connecting());
    assert!(matches!(
        self_fx.last_apply_outcome(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.graph().edges.len(), 1);
    let sl = store.graph().edges.values().next().unwrap();
    assert_eq!((sl.source, sl.target), (a, a));
    store.set_policy(GraphPolicy::default());

    // P1-4: Arming connect while pointer is occluded near viewport edge must NOT trigger auto-pan.
    let mut o_engine = CanvasEngine::new(CanvasProfile::spatial_hypertext());
    let _ = frame(&mut o_engine, &store);
    let mut occ_ctx = focused_ctx();
    occ_ctx.over_occluder = true;
    o_engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(pointer(4.0, 4.0)),
        occ_ctx,
    );
    let armed_occ = o_engine.begin_connect_from_node(&store, a, None);
    assert!(o_engine.is_connecting());
    assert!(
        !armed_occ.needs_tick,
        "occluded toolbar click near viewport edge must not start edge auto-pan"
    );

    // P1-5: ToolMode::Passthrough refuses programmatic connect; ToolMode::Custom/Hand complete
    // ClickArmed cleanly on target click without creating dual gestures.
    o_engine.cancel_active_gesture();
    o_engine.set_tool_mode(ToolMode::Passthrough);
    let _ = o_engine.begin_connect_from_node(&store, a, None);
    assert!(!o_engine.is_connecting());

    for tool in [ToolMode::Custom, ToolMode::Hand] {
        o_engine.set_tool_mode(tool);
        o_engine.begin_connect_from_node(&store, a, None);
        assert!(o_engine.is_connecting());
        let done = o_engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(490.0, 200.0)),
            focused_ctx(),
        );
        assert!(!o_engine.is_connecting());
        assert_eq!(o_engine.captured_button(), None);
        assert!(matches!(
            done.last_apply_outcome(),
            Some(ApplyOutcome::Applied(_))
        ));
    }

    // P2-2: NodeBodyConnectModifier::Alt/AltShift reject control/meta; Secondary uses only_secondary.
    let ctrl_alt = ModifiersState::ALT.with_control(true);
    let meta_alt_shift = ModifiersState::ALT.with_shift(true).with_meta(true);
    assert!(!NodeBodyConnectModifier::Alt.matches(ctrl_alt));
    assert!(!NodeBodyConnectModifier::AltShift.matches(meta_alt_shift));
    assert!(
        !NodeBodyConnectModifier::Secondary
            .matches(ModifiersState::SECONDARY.with_control(true).with_meta(true))
    );
}
