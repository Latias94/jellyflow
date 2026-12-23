//! Regression tests for every verified P0, P1, and P2 v0.18 audit fix inside `crates/jellyflow`.

use jellyflow::paint::{
    CanvasChromeStyle, ConnectHandleGlyph, ConnectHandleVisualStyle, EdgeLabelPass,
    EdgeLabelPassScratch, InteractionOverlayScene, OverlayLayer, OverlayPrimitive,
    build_interaction_overlay_primitives,
};
use jellyflow::*;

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
