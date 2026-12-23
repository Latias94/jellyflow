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
