use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(800., 600.);

fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(100., 80.))
}

fn frame(engine: &mut CanvasEngine, store: &GraphStore) -> FramePlan {
    let mount = engine.begin_frame(store, SIZE);
    engine.finish_frame(store, mount, [])
}

fn send(engine: &mut CanvasEngine, store: &mut GraphStore, input: CanvasInput) -> CanvasEffects {
    engine.dispatch(store, input, InputContext::default())
}

fn pointer(pos: ViewPoint) -> PointerSample {
    PointerSample::new(
        pos,
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        1.,
        1,
    )
}

fn assert_at(camera: ViewportTransform, center: CanvasPoint, expected: ViewPoint) {
    let pos = camera.screen_point_for_canvas(center).unwrap();
    assert!(pos.distance_to(expected) < 0.001, "{pos:?} vs {expected:?}");
}

#[test]
fn anchors_sanitize_public_fields_and_resolve_against_safe_bounds() {
    assert_eq!(ViewportAnchor::default(), ViewportAnchor::CENTER);
    assert_eq!(
        ViewportAnchor::new(-2., 1.5),
        ViewportAnchor { x: 0., y: 1. }
    );
    assert_eq!(
        ViewportAnchor::new(f32::INFINITY, f32::NAN),
        ViewportAnchor::CENTER
    );
    let mut e = CanvasEngine::default();
    e.set_safe_insets(ViewInsets::new(20., 100., 80., 50.));
    let safe = e.safe_viewport_rect(SIZE);
    assert_eq!(
        ViewportAnchor::LEFT_THIRD.resolve_in(safe),
        Some(ViewPoint::new(212.5, 270.))
    );
    assert_eq!(
        ViewportAnchor::TOP_THIRD.resolve_in(safe),
        Some(ViewPoint::new(375., 185.))
    );
    assert_eq!(
        ViewportAnchor { x: f32::NAN, y: 5. }.resolve_in(safe),
        Some(ViewPoint::new(375., 520.))
    );
    assert_eq!(ViewportAnchor::CENTER.resolve_in(ViewRect::default()), None);
    let anchor = ViewportAnchor::new(0.22, 0.5);
    let world = CanvasPoint::new(1300., 400.);
    let target = e.viewport_anchored_on(SIZE, world, anchor, 2.).unwrap();
    assert_eq!(e.viewport(), ViewportTransform::default());
    assert!(e.center_on_anchored(SIZE, world, anchor, 2., None));
    assert_eq!(e.viewport(), target);
    assert_at(target, world, ViewPoint::new(193., 270.));
    assert!(e.can_navigate_back());
}

fn folded_tree() -> (GraphStore, [NodeId; 5]) {
    let mut g: Graph = Graph::new();
    let parent = g.add_node(card(0., 0.).with_collapsed(true));
    let container = g.add_node(
        card(1000., 50.)
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    let root = g.add_node(
        card(1100., 100.)
            .with_branch_parent(parent, 0)
            .with_container(container),
    );
    let child = g.add_node(
        card(1400., 100.)
            .with_branch_parent(root, 0)
            .with_container(container),
    );
    let leaf = g.add_node(card(2000., 100.).with_branch_parent(child, 0));
    g.add_node(card(5000., 100.).with_container(container));
    (GraphStore::new(g), [parent, container, root, child, leaf])
}

#[test]
fn focus_obeys_visibility_permissions_unfolds_both_axes_and_selects_once() {
    let (store, [parent, container, root, _, _]) = folded_tree();
    let mut profile = CanvasProfile::default();
    profile.camera = profile
        .camera
        .with_default_focus_min_zoom(Some(1.5))
        .with_safe_insets(ViewInsets::new(20., 100., 80., 50.));
    let mut e = CanvasEngine::new(profile);
    frame(&mut e, &store);
    e.set_focus_root(&store, Some(container));
    let opts = FocusOptions::default()
        .with_viewport_anchor(ViewportAnchor::new(0.22, 0.5))
        .with_select(true);
    for denied in [
        opts.with_allow_exit_focus_root(false),
        opts.with_allow_unfold(false),
    ] {
        assert!(!e.focus_node_with(&store, root, denied).redraw);
        assert_eq!(e.view().focus_root(), Some(container));
        assert!(e.view().is_container_collapsed(container));
        assert!(e.view().is_collapsed(parent));
        assert!(e.view().selection().nodes.is_empty());
    }
    let effects = e.focus_node_with(&store, root, opts);
    assert!(effects.redraw && e.view().is_node_effectively_visible(root));
    assert!(effects.events.contains(&CanvasEvent::NodeFoldToggled {
        node: parent,
        collapsed: false,
        view_local: true
    }));
    assert!(effects.events.contains(&CanvasEvent::ContainerFoldChanged {
        node: container,
        collapsed: false,
    }));
    assert!(effects.events.contains(&CanvasEvent::FocusRootChanged {
        root: None,
        origin: ChangeOrigin::Programmatic
    }));
    assert!(effects.events.contains(&CanvasEvent::SelectionChanged {
        selection: e.view().selection().clone(),
        origin: ChangeOrigin::Programmatic
    }));
    assert!(e.view().selection().nodes.contains(&root));
    assert_eq!(e.viewport().zoom, 1.5);
    assert_at(
        e.viewport(),
        CanvasPoint::new(1150., 140.),
        ViewPoint::new(193., 270.),
    );
    let effects = e.focus_node_with(
        &store,
        root,
        opts.with_min_zoom(2.).with_insets(ViewInsets::ZERO),
    );
    assert_eq!(e.viewport().zoom, 2.);
    assert_at(
        e.viewport(),
        CanvasPoint::new(1150., 140.),
        ViewPoint::new(176., 300.),
    );
    assert!(
        !effects
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::SelectionChanged { .. }))
    );
    e.set_view_container_collapsed(&store, container, Some(true));
    e.focus_node(&store, root, 0.5, None);
    assert!(e.view().is_node_effectively_visible(root));
    assert_eq!(e.viewport().zoom, 2.);
}

#[test]
fn focus_unfolds_and_frames_unselectable_nodes_without_replacing_selection() {
    for global in [false, true] {
        let mut graph: Graph = Graph::new();
        let mut parent = card(0., 0.).with_collapsed(true);
        parent.selectable = Some(true);
        let parent = graph.add_node(parent);
        let mut child = card(1400., 100.).with_branch_parent(parent, 0);
        child.selectable = (!global).then_some(false);
        let child = graph.add_node(child);
        let mut store = GraphStore::new(graph);
        store.set_policy(GraphPolicy::default().with_selectable(!global));
        let mut engine = CanvasEngine::default();
        frame(&mut engine, &store);
        engine.select_node(&store, Some(parent));
        let selection = engine.view().selection().clone();
        assert!(selection.nodes.contains(&parent));
        assert!(!engine.view().is_node_effectively_visible(child));
        let effects =
            engine.focus_node_with(&store, child, FocusOptions::default().with_select(true));
        assert!(engine.view().is_node_effectively_visible(child));
        assert_at(
            engine.viewport(),
            CanvasPoint::new(1450., 140.),
            ViewPoint::new(400., 300.),
        );
        assert_eq!(engine.view().selection(), &selection);
        assert!(
            !effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::SelectionChanged { .. }))
        );
    }
}

#[test]
fn subtree_reveal_projects_visibility_depth_and_occluders_without_mutation() {
    let (store, [parent, container, root, child, _]) = folded_tree();
    let mut e = CanvasEngine::default();
    e.set_minimap_override(Some(None), None);
    let options = RevealOptions::default()
        .with_margin_px(0.)
        .with_viewport_anchor(ViewportAnchor::new(0.22, 0.5));
    let target = |max_depth| RevealTarget::BranchSubtree { root, max_depth };
    let cold = e.plan_reveal(&store, target(None), SIZE, options).unwrap();
    assert_at(
        cold.target_viewport,
        CanvasPoint::new(1600., 140.),
        ViewPoint::new(176., 300.),
    );
    frame(&mut e, &store);
    e.set_occluders(&[ViewRect::new(
        ViewPoint::default(),
        ViewSize::new(100., 600.),
    )]);
    assert!(
        e.plan_reveal(&store, target(None), SIZE, options.with_allow_unfold(false))
            .is_none()
    );
    for (depth, x) in [(Some(0), 1150.), (Some(1), 1300.), (None, 1600.)] {
        let plan = e.plan_reveal(&store, target(depth), SIZE, options).unwrap();
        assert_eq!(plan.unfolded_ancestors, [parent]);
        assert_eq!(plan.unfolded_containers, [container]);
        assert_at(
            plan.target_viewport,
            CanvasPoint::new(x, 140.),
            ViewPoint::new(254., 300.),
        );
        assert!(!e.view().is_node_effectively_visible(root));
    }
    e.set_view_collapsed(&store, child, Some(true));
    let plan = e.plan_reveal(&store, target(None), SIZE, options).unwrap();
    assert_at(
        plan.target_viewport,
        CanvasPoint::new(1300., 140.),
        ViewPoint::new(254., 300.),
    );
    e.apply_reveal(&store, &plan, None);
    assert_eq!(e.viewport(), plan.target_viewport);
    e.restore_reveal(&store, &plan.restore, None);
    assert!(e.view().is_collapsed(parent) && e.view().is_container_collapsed(container));
    assert_eq!(e.viewport(), ViewportTransform::default());
}

#[test]
fn subtree_fit_respects_padding_range_and_visible_branch_depth() {
    let (store, [parent, container, root, _, leaf]) = folded_tree();
    let mut profile = CanvasProfile::default();
    profile.camera.safe_insets = ViewInsets::new(10., 100., 30., 0.);
    profile.camera.fit_view_padding_px = 50.;
    profile.camera.zoom_range = ZoomRange::new(0.4, 2.);
    let mut e = CanvasEngine::new(profile);
    frame(&mut e, &store);
    let effects = e.fit_subtree(&store, root, None, None, Some(ViewportTransition::SPRING));
    assert!(effects.needs_tick && effects.redraw);
    assert!(
        effects
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::NodeFoldToggled{node,..} if *node==parent))
    );
    assert!(effects.events.iter().any(
        |event| matches!(event, CanvasEvent::ContainerFoldChanged{node, collapsed: false} if *node==container)
    ));
    assert_eq!(e.viewport_destination().zoom, 0.6);
    assert_at(
        e.viewport_destination(),
        CanvasPoint::new(1600., 140.),
        ViewPoint::new(350., 290.),
    );
    e.fit_subtree(&store, root, None, Some(1.), None);
    assert_eq!(e.viewport().zoom, 1.);
    e.fit_subtree(&store, root, Some(0), Some(20.), None);
    assert_eq!(e.viewport().zoom, 2.);
    assert_at(
        e.viewport(),
        CanvasPoint::new(1150., 140.),
        ViewPoint::new(350., 290.),
    );
    e.fit_subtree(&store, root, Some(1), None, None);
    assert_eq!(e.viewport().zoom, 1.5);
    e.set_view_hidden_nodes(&store, [leaf]);
    e.fit_subtree(&store, root, None, None, None);
    assert_eq!(e.viewport().zoom, 1.5);
    assert_at(
        e.viewport(),
        CanvasPoint::new(1300., 140.),
        ViewPoint::new(350., 290.),
    );
}

#[test]
fn indicators_exclude_expanded_backdrops_and_keep_collapsed_summaries() {
    let legacy: OffscreenIndicatorPolicy = serde_json::from_str(
        r#"{"kind":"active","max_indicators":8,"cluster_distance_px":48.0,"selected_only":false}"#,
    )
    .unwrap();
    assert_eq!(legacy, OffscreenIndicatorPolicy::standard());
    let mut g: Graph = Graph::new();
    let empty = g.add_node(card(-600., 260.).with_is_container(true));
    let populated = g.add_node(card(1100., 260.).with_is_container(true));
    let member = g.add_node(card(1150., 260.).with_container(populated));
    let closed = g.add_node(
        card(350., -800.)
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    g.add_node(card(350., -790.).with_container(closed));
    let store = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.set_offscreen_indicator_policy(legacy);
    let presented = frame(&mut e, &store);
    let items = presented.offscreen_indicators();
    assert_eq!(items.len(), 2);
    assert!(
        items
            .iter()
            .all(|i| [member, closed].contains(&i.representative) && i.count == 1)
    );
    e.set_offscreen_indicator_policy(OffscreenIndicatorPolicy::Active {
        max_indicators: 8,
        cluster_distance_px: 0.,
        selected_only: false,
        include_containers: true,
    });
    let presented = frame(&mut e, &store);
    let items = presented.offscreen_indicators();
    assert_eq!(items.iter().map(|i| i.count).sum::<usize>(), 4);
    assert!(items.iter().any(|i| i.representative == empty));
    e.set_offscreen_indicator_policy(OffscreenIndicatorPolicy::selected_only());
    e.select_node(&store, Some(populated));
    assert!(frame(&mut e, &store).offscreen_indicators().is_empty());
    e.select_node(&store, Some(closed));
    assert_eq!(
        frame(&mut e, &store).offscreen_indicators()[0].representative,
        closed
    );
}

#[test]
fn pills_avoid_clipped_cards_and_other_pills_along_the_same_edge() {
    let mut g: Graph = Graph::new();
    g.add_node(card(750., 260.));
    for _ in 0..12 {
        g.add_node(card(1150., 260.));
    }
    g.add_node(card(1150., 270.));
    let store = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.set_safe_insets(ViewInsets::all(20.));
    e.set_offscreen_indicator_policy(OffscreenIndicatorPolicy::Active {
        max_indicators: 8,
        cluster_distance_px: 1.,
        selected_only: false,
        include_containers: false,
    });
    let presented = frame(&mut e, &store);
    let items = presented.offscreen_indicators();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].count, 12);
    assert_eq!(items[0].screen_rect.size, ViewSize::new(45., 22.));
    assert_eq!(items[1].screen_rect.size, ViewSize::new(38., 22.));
    assert!(!items[0].screen_rect.intersects(items[1].screen_rect));
    let card = ViewRect::new(ViewPoint::new(750., 260.), ViewSize::new(100., 80.));
    for item in items {
        assert_eq!(item.screen_rect.right(), 778.);
        assert_eq!(item.screen_rect.center(), Some(item.screen_pos));
        assert!(!item.screen_rect.intersects(card));
    }
}

#[test]
fn indicator_hits_override_cards_support_scaled_bounds_and_focus_only_on_click() {
    let mut g: Graph = Graph::new();
    let behind = g.add_node(card(700., 0.).with_fixed_size(CanvasSize::new(140., 600.)));
    let rep = g.add_node(card(1150., 260.));
    g.add_node(card(1300., 260.));
    let mut store = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.set_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard());
    e.select_node(&store, Some(behind));
    let mut plan = frame(&mut e, &store);
    let item = plan.offscreen_indicators()[0];
    let hit = HitTarget::OffscreenIndicator(rep);
    let pos = item.screen_pos;
    assert_eq!(plan.hit_plan.pick(e.view(), &store, pos), hit);
    assert_eq!(hit.owner_node(&store), None);
    let detail = plan.hit_plan.pick_detail(e.view(), &store, pos);
    assert_eq!(
        detail.part,
        CanvasPart::OffscreenIndicator {
            representative: rep
        }
    );
    assert_eq!(detail.bounds, Some(item.screen_rect));
    let scaled = ViewRect::new(ViewPoint::new(710., 240.), ViewSize::new(76., 44.));
    let mut hits = FrameHits::default();
    hits.push_offscreen_indicator(rep, scaled);
    assert!(e.publish_frame_hits(&mut plan, hits));
    assert_eq!(
        plan.hit_plan.pick(e.view(), &store, pos),
        HitTarget::Background
    );
    let scaled_pos = scaled.center().unwrap();
    assert_eq!(plan.hit_plan.pick(e.view(), &store, scaled_pos), hit);
    let id = OverlayId::new(1);
    plan.hit_plan.register_overlay(id, scaled, None);
    assert_eq!(
        plan.hit_plan.pick(e.view(), &store, scaled_pos),
        HitTarget::Overlay(id)
    );
    let pos = ViewPoint::new(740., 110.);
    let before = e.view().node_rect(&store, behind);
    send(&mut e, &mut store, CanvasInput::PointerMove(pointer(pos)));
    assert_eq!(e.presentation(&store).hovered_node, Some(behind));
    let hover = send(
        &mut e,
        &mut store,
        CanvasInput::PointerMove(pointer(scaled_pos)),
    );
    assert_eq!(hover.cursor, Some(CursorHint::Pointer));
    assert_eq!(e.presentation(&store).hovered_node, None);
    assert_eq!(e.presentation(&store).hovered_edge, None);
    assert!(
        send(
            &mut e,
            &mut store,
            CanvasInput::PointerDown(pointer(scaled_pos))
        )
        .consumed
    );
    send(&mut e, &mut store, CanvasInput::PointerMove(pointer(pos)));
    let cancelled = send(
        &mut e,
        &mut store,
        CanvasInput::PointerUp(pointer(scaled_pos)),
    );
    assert!(cancelled.consumed && !e.is_camera_active());
    assert!(
        !cancelled
            .events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::OffscreenIndicatorClicked { .. }))
    );
    assert!(
        send(
            &mut e,
            &mut store,
            CanvasInput::PointerDown(pointer(scaled_pos))
        )
        .consumed
    );
    let effects = send(
        &mut e,
        &mut store,
        CanvasInput::PointerUp(pointer(scaled_pos)),
    );
    assert!(effects.redraw && effects.consumed && effects.needs_tick);
    assert!(
        effects
            .events
            .contains(&CanvasEvent::OffscreenIndicatorClicked {
                representative: rep,
                count: 2,
                includes_selected: false
            })
    );
    assert_eq!(e.viewport(), ViewportTransform::default());
    for _ in 0..120 {
        if !e.is_camera_active() {
            break;
        }
        send(&mut e, &mut store, CanvasInput::Tick { dt_secs: 0.01 });
    }
    assert!(!e.is_camera_active());
    assert_at(
        e.viewport(),
        CanvasPoint::new(1200., 300.),
        ViewPoint::new(400., 300.),
    );
    assert_eq!(e.viewport().zoom, 1.);
    assert_eq!(
        e.view()
            .selection()
            .nodes
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [behind]
    );
    assert_eq!(e.view().node_rect(&store, behind), before);
}

#[test]
fn zoom_at_pins_the_requested_world_point_and_queries_follow_the_rendered_camera() {
    let mut store = GraphStore::new(Graph::<()>::new());
    let mut e = CanvasEngine::default();
    e.set_safe_insets(ViewInsets::new(20., 80., 60., 40.));
    frame(&mut e, &store);
    let anchor = ViewPoint::new(160., 100.);
    let world = e.viewport().canvas_point_at_screen(anchor).unwrap();
    assert!(e.zoom_at(SIZE, anchor, 2., Some(ViewportTransition::SPRING)));
    let goal = e.viewport_destination();
    assert!(!e.zoom_at(
        ViewSize::new(200., 300.),
        ViewPoint::new(f32::NAN, 0.),
        1.,
        None
    ));
    assert!(!e.zoom_at(SIZE, anchor, 0., None));
    assert_eq!(e.viewport_size(), SIZE);
    assert_eq!(e.viewport_destination(), goal);
    assert_eq!(
        e.visible_canvas_rect(SIZE).unwrap().size,
        CanvasSize::new(800., 600.)
    );
    send(&mut e, &mut store, CanvasInput::Tick { dt_secs: 0.025 });
    assert_at(e.viewport(), world, anchor);
    assert!(e.viewport().zoom > 1. && e.viewport().zoom < 2.);
    e.settle_animations();
    assert_eq!(e.viewport(), goal);
    assert_at(goal, world, anchor);
    assert_eq!(
        e.visible_canvas_rect(SIZE),
        Some(CanvasRect::new(
            CanvasPoint::new(80., 50.),
            CanvasSize::new(400., 300.)
        ))
    );
    assert_eq!(
        e.safe_canvas_rect(SIZE),
        Some(CanvasRect::new(
            CanvasPoint::new(100., 60.),
            CanvasSize::new(340., 260.)
        ))
    );
    assert_eq!(e.visible_canvas_rect(ViewSize::default()), None);
    assert_eq!(e.safe_canvas_rect(ViewSize::default()), None);
    assert!(e.zoom_at(SIZE, anchor, 50., None));
    assert_eq!(e.viewport().zoom, e.profile().camera.zoom_range.max());
    assert_at(e.viewport(), world, anchor);
}

#[test]
fn settlement_snaps_all_channels_once_and_preserves_the_motion_profile() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(40., 40.));
    let b = graph.add_node(card(210., 60.));
    let child = graph.add_node(card(400., 60.).with_branch_parent(a, 0));
    graph.add_edge(Edge::between_nodes(a, child));
    let mut store = GraphStore::new(graph);
    let mut e = CanvasEngine::default();
    let motion = e.effective_motion();
    frame(&mut e, &store);
    send(
        &mut e,
        &mut store,
        // Keep the stationary pointer inside the card before and after layout and zoom.
        CanvasInput::PointerMove(pointer(ViewPoint::new(120., 95.))),
    );
    assert_eq!(e.presentation(&store).hovered_node, Some(a));
    e.set_view_collapsed(&store, a, Some(true));
    let ghosts = frame(&mut e, &store);
    assert!(ghosts.exiting_nodes.iter().any(|n| n.id == child));
    assert!(!ghosts.exiting_edges.is_empty());
    let destination = CanvasPoint::new(80., 60.);
    assert!(e.set_view_layout_overrides(a, [(a, destination)], true));
    assert!(e.set_drag_preview_overrides([(b, CanvasPoint::new(350., 150.))], true));
    assert!(e.zoom_at(
        SIZE,
        ViewPoint::default(),
        1.25,
        Some(ViewportTransition::SPRING)
    ));
    let goal = e.viewport_destination();
    let active = e.diagnostics().needs_tick;
    assert!(active.viewport_animation && active.layout_animation && active.preview_animation);
    assert!(active.optical_animation && active.exit_ghost_animation);
    let fx = e.settle_animations();
    assert!(fx.redraw && !fx.needs_tick && !fx.needs_visual_frame);
    assert_eq!(e.viewport(), goal);
    assert_eq!(e.settled_zoom(), goal.zoom);
    assert_eq!(e.zoom_scale_ratio(), 1.);
    assert_eq!(e.viewport_motion_kind(), ViewportMotionKind::Idle);
    assert_eq!(
        fx.events
            .iter()
            .find_map(|event| if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }),
        Some(ViewportSettled::new(goal, SIZE, e.lod()))
    );
    assert!(fx.events.contains(&CanvasEvent::ViewportChanged {
        viewport: goal,
        origin: ChangeOrigin::Programmatic
    }));
    assert_eq!(
        fx.events
            .iter()
            .filter(|ev| **ev == CanvasEvent::LayoutAnimationSettled)
            .count(),
        1
    );
    assert_eq!(e.presented_pos(a), Some(destination));
    assert_eq!(e.presented_pos(b), e.view().view_resting_pos(b));
    assert!(e.view().drag_preview_overrides().is_empty());
    assert_eq!(e.presented_rect(&store, child), None);
    let rested = frame(&mut e, &store);
    assert!(rested.exiting_nodes.is_empty() && rested.exiting_edges.is_empty());
    assert_eq!(rested.presentation.hovered_node, Some(a));
    assert_eq!(
        rested
            .foreground_nodes
            .iter()
            .find(|item| item.id == a)
            .unwrap()
            .hover_progress,
        1.
    );
    assert!(!e.needs_visual_frame());
    let idle = e.settle_animations();
    assert!(!idle.redraw && idle.events.is_empty());
    assert_eq!(
        idle.events
            .iter()
            .find_map(|event| if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }),
        None
    );
    assert_eq!(e.effective_motion(), motion);
    e.set_emphasis_mode(EmphasisMode::Custom {
        nodes: [a].into_iter().collect(),
        edges: Default::default(),
    });
    assert!(e.needs_visual_frame());
    assert!(e.settle_animations().redraw);
    let next = frame(&mut e, &store);
    assert_eq!(
        next.foreground_nodes
            .iter()
            .find(|item| item.id == b)
            .unwrap()
            .emphasis_dim,
        1.
    );
    assert!(!e.needs_visual_frame());
    assert!(e.zoom_at(
        SIZE,
        ViewPoint::default(),
        2.,
        Some(ViewportTransition::SPRING)
    ));
    assert!(e.is_camera_active());
}

#[test]
fn settlement_retires_pending_wakes_and_stops_a_coast_in_place() {
    let mut store = GraphStore::new(Graph::<()>::new());
    let mut e = CanvasEngine::default();
    frame(&mut e, &store);
    for delay in [0.1, 0.] {
        e.set_viewport_settle_delay_secs(delay);
        let size = if delay == 0. {
            SIZE
        } else {
            ViewSize::new(810., 610.)
        };
        e.set_viewport_size(size);
        let old = e.pending_viewport_settle_wake().unwrap();
        let fx = e.settle_animations();
        assert!(
            matches!(fx.events.iter().find_map(|event|if let CanvasEvent::ViewportSettled(value)=event{Some(*value)}else{None}), Some(s) if s.viewport_size == size)
        );
        assert!(fx.redraw && e.pending_viewport_settle_wake().is_none());
        assert_eq!(
            e.on_viewport_settle_timer_elapsed_for(old.generation)
                .events
                .iter()
                .find_map(|event| if let CanvasEvent::ViewportSettled(value) = event {
                    Some(*value)
                } else {
                    None
                }),
            None
        );
    }
    let pan = |x, t| {
        PointerSample::new(
            ViewPoint::new(x, 250.),
            PointerButton::Middle,
            ModifiersState::default(),
            SIZE,
            t,
            1,
        )
    };
    send(&mut e, &mut store, CanvasInput::PointerDown(pan(100., 0.)));
    send(
        &mut e,
        &mut store,
        CanvasInput::PointerMove(pan(160., 0.02)),
    );
    send(&mut e, &mut store, CanvasInput::PointerUp(pan(190., 0.03)));
    assert!(e.is_camera_active());
    let last = e.viewport();
    let fx = e.settle_animations();
    assert_eq!(e.viewport(), last);
    assert!(
        matches!(fx.events.iter().find_map(|event|if let CanvasEvent::ViewportSettled(value)=event{Some(*value)}else{None}), Some(s) if s.viewport == last)
    );
    assert!(
        !fx.events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::ViewportChanged { .. }))
    );
    assert!(!e.needs_visual_frame());
}

fn assert_selection(e: &CanvasEngine, effects: &CanvasEffects, nodes: &[NodeId]) {
    let mut expected = Selection::default();
    expected.nodes.extend(nodes.iter().copied());
    assert_eq!(e.view().selection(), &expected);
    let events: Vec<_> = effects
        .events
        .iter()
        .filter(|event| matches!(event, CanvasEvent::SelectionChanged { .. }))
        .collect();
    assert_eq!(
        events,
        [&CanvasEvent::SelectionChanged {
            selection: expected,
            origin: ChangeOrigin::Programmatic
        }]
    );
    assert!(effects.redraw);
}

#[test]
fn batch_folds_project_both_axes_once_and_restore_authored_state() {
    let (store, [parent, container, root, child, leaf]) = folded_tree();
    let mut e = CanvasEngine::default();
    frame(&mut e, &store);
    let before = e.presented_rect(&store, container).unwrap();
    let geometry = e.view().revisions().geometry;
    let expanded = e.expand_all_view_folds(&store, true);
    assert_eq!(e.view().revisions().geometry, geometry + 1);
    assert!(expanded.redraw && expanded.needs_tick);
    assert!(expanded.events.contains(&CanvasEvent::NodeFoldToggled {
        node: parent,
        collapsed: false,
        view_local: true
    }));
    assert!(
        expanded
            .events
            .contains(&CanvasEvent::ContainerFoldChanged {
                node: container,
                collapsed: false
            })
    );
    assert!(e.view().is_node_effectively_visible(leaf));
    assert_eq!(e.presented_rect(&store, container), Some(before));
    assert_eq!(e.presented_pos(root), e.view().view_resting_pos(container));
    e.settle_animations();
    assert_eq!(
        e.presented_rect(&store, container).unwrap().size.height,
        80.
    );
    assert_eq!(e.presented_pos(root), e.view().view_resting_pos(root));
    assert!(!e.expand_all_view_folds(&store, true).redraw);
    e.select_subtree(&store, root);
    let geometry = e.view().revisions().geometry;
    let restored = e.clear_view_fold_overrides(&store, false);
    assert_eq!(e.view().revisions().geometry, geometry + 1);
    assert_selection(&e, &restored, &[]);
    assert!(restored.events.contains(&CanvasEvent::NodeFoldToggled {
        node: parent,
        collapsed: true,
        view_local: true
    }));
    assert!(
        restored
            .events
            .contains(&CanvasEvent::ContainerFoldChanged {
                node: container,
                collapsed: true
            })
    );
    assert_eq!(e.presented_rect(&store, container), Some(before));
    assert_eq!(e.presented_rect(&store, child), None);
    assert!(!e.is_layout_animating());
    let state = e.save_view_state();
    assert!(state.fold_overrides.is_empty() && state.container_fold_overrides.is_empty());
    assert!(
        store.node(parent).unwrap().collapsed && store.node(container).unwrap().container_collapsed
    );
    assert!(e.clear_view_fold_overrides(&store, true).events.is_empty());
    e.set_reduce_motion(true);
    let instant = e.expand_all_view_folds(&store, true);
    assert!(instant.redraw && !instant.needs_visual_frame);
    assert_eq!(e.presented_pos(root), e.view().view_resting_pos(root));
}

#[test]
fn depth_folds_walk_past_closed_ancestors_and_respect_the_focus_root() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(20., 20.));
    let child = g.add_node(card(180., 20.).with_branch_parent(root, 0));
    let grandchild = g.add_node(card(350., 20.).with_branch_parent(child, 0));
    let leaf = g.add_node(card(550., 20.).with_branch_parent(grandchild, 0));
    let other = g.add_node(card(20., 200.));
    g.add_node(card(180., 200.).with_branch_parent(other, 0));
    let store = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &store);
    e.select_node(&store, Some(leaf));
    let folded = e.set_view_collapsed_to_depth(&store, 0, true);
    assert_selection(&e, &folded, &[]);
    assert_eq!(
        folded
            .events
            .iter()
            .filter(|ev| matches!(
                ev,
                CanvasEvent::NodeFoldToggled {
                    collapsed: true,
                    ..
                }
            ))
            .count(),
        4
    );
    assert!(folded.needs_visual_frame);
    assert!(!e.save_view_state().fold_overrides.contains_key(&leaf));
    assert!(
        e.set_view_collapsed_to_depth(&store, 0, false)
            .events
            .is_empty()
    );
    e.settle_animations();
    let opened = e.set_view_collapsed_to_depth(&store, 2, true);
    assert!(opened.needs_tick);
    assert!(!e.view().is_collapsed(root) && !e.view().is_collapsed(child));
    assert!(e.view().is_collapsed(grandchild));
    assert!(e.view().is_node_effectively_visible(grandchild));
    assert!(!e.view().is_node_effectively_visible(leaf));
    e.settle_animations();
    e.set_focus_root(&store, Some(child));
    e.set_view_collapsed_to_depth(&store, 0, false);
    assert!(e.view().is_collapsed(child));
    assert!(!e.view().is_collapsed(other));
    e.set_view_collapsed_to_depth(&store, usize::MAX, false);
    assert!(e.view().is_node_effectively_visible(leaf));
    let cleared = e.clear_view_fold_overrides(&store, false);
    assert!(cleared.events.is_empty());
    assert!(e.save_view_state().fold_overrides.is_empty());
}

#[test]
fn bulk_selection_keeps_branch_and_container_membership_independent() {
    let mut g: Graph = Graph::new();
    let container = g.add_node(card(0., 0.).with_is_container(true));
    let nested = g.add_node(
        card(100., 100.)
            .with_is_container(true)
            .with_container(container),
    );
    let root = g.add_node(card(50., 30.).with_container(container));
    let member = g.add_node(
        card(210., 100.)
            .with_container(nested)
            .with_branch_parent(root, 0),
    );
    let distant = g.add_node(card(2000., 120.).with_branch_parent(root, 1));
    let hidden = g.add_node(
        card(260., 320.)
            .with_container(container)
            .with_branch_parent(root, 2),
    );
    let mut blocked = card(410., 200.)
        .with_container(container)
        .with_branch_parent(root, 3);
    blocked.selectable = Some(false);
    g.add_node(blocked);
    let store = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.set_view_node_hidden(&store, hidden, true);
    e.set_emphasis_mode(EmphasisMode::selection_neighborhood(0));
    let fx = e.select_all(&store);
    assert_selection(&e, &fx, &[container, nested, root, member, distant]);
    let unchanged = e.select_all(&store);
    assert!(!unchanged.redraw && unchanged.events.is_empty());
    let fx = e.select_subtree(&store, root);
    assert_selection(&e, &fx, &[root, member, distant]);
    e.settle_animations();
    let plan = frame(&mut e, &store);
    let dim = |id| {
        plan.foreground_nodes
            .iter()
            .chain(&plan.backdrop_nodes)
            .find(|item| item.id == id)
            .unwrap()
            .emphasis_dim
    };
    assert_eq!(dim(root), 0.);
    assert_eq!(dim(nested), 1.);
    let fx = e.select_container_members(&store, container);
    assert_selection(&e, &fx, &[nested, root, member]);
    let fx = e.select_container_members(&store, root);
    assert_selection(&e, &fx, &[]);
    e.set_view_container_collapsed_with_animation(&store, nested, Some(true), false);
    let fx = e.select_container_members(&store, container);
    assert_selection(&e, &fx, &[nested, root]);
    e.set_view_collapsed_with_animation(&store, root, Some(true), false);
    let fx = e.select_subtree(&store, root);
    assert_selection(&e, &fx, &[root]);
    let fx = e.select_subtree(&store, NodeId::from_u64(9999));
    assert_selection(&e, &fx, &[]);
    let mut graph = store.graph().clone();
    graph.nodes.get_mut(&root).unwrap().selectable = Some(true);
    let restricted = GraphStore::new(graph).with_policy(GraphPolicy::dag().with_selectable(false));
    let fx = e.select_all(&restricted);
    assert_selection(&e, &fx, &[root]);
}

#[test]
fn cancel_active_gesture_releases_capture_and_discards_live_geometry() {
    let mut g: Graph = Graph::new();
    let id = g.add_node(card(100., 100.).with_resizable(true));
    let mut store = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.select_node(&store, Some(id));
    let plan = frame(&mut e, &store);
    let original = e.presented_rect(&store, id).unwrap();
    let handle = plan
        .resize_handles()
        .iter()
        .find(|h| h.handle == ResizeHandle::BottomRight)
        .unwrap()
        .screen_pos;
    for (start, resizing) in [(handle, true), (ViewPoint::new(140., 140.), false)] {
        let end = ViewPoint::new(start.x + 70., start.y + 50.);
        let down = send(&mut e, &mut store, CanvasInput::PointerDown(pointer(start)));
        assert_eq!(
            down.capture,
            PointerCaptureEffect::Capture(PointerButton::Left)
        );
        send(&mut e, &mut store, CanvasInput::PointerMove(pointer(end)));
        let live = e.presented_rect(&store, id).unwrap();
        e.settle_animations();
        assert_eq!(e.captured_button(), Some(PointerButton::Left));
        assert_eq!(e.presented_rect(&store, id), Some(live));
        if resizing {
            assert!(live.size.width > original.size.width);
        } else {
            assert!(live.origin.x > original.origin.x);
        }
        let cancelled = e.cancel_active_gesture();
        assert!(cancelled.redraw && cancelled.consumed);
        assert_eq!(cancelled.capture, PointerCaptureEffect::Release);
        assert_eq!(e.captured_button(), None);
        assert_eq!(e.presented_rect(&store, id), Some(original));
        assert_eq!(
            e.cancel_active_gesture().capture,
            PointerCaptureEffect::NoChange
        );
        assert!(!send(&mut e, &mut store, CanvasInput::PointerUp(pointer(end))).consumed);
        assert_eq!(store.node(id).unwrap().pos, original.origin);
    }
    let other = GraphStore::new(store.graph().clone());
    assert_eq!(e.presented_rect(&other, id), None);
}
