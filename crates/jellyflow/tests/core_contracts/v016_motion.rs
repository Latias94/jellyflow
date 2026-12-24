use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(800.0, 600.0);
fn point(x: f32, y: f32) -> CanvasPoint {
    CanvasPoint::new(x, y)
}

fn card(x: f32, y: f32) -> Node {
    Node::new("card", point(x, y), ()).with_fixed_size(CanvasSize::new(100.0, 60.0))
}

fn scene() -> (CanvasEngine, GraphStore, NodeId, NodeId) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100.0, 100.0));
    let b = graph.add_node(card(400.0, 100.0).with_branch_parent(a, 0));
    graph.add_edge(Edge::between_nodes(a, b));
    let mut engine = CanvasEngine::default();
    let store = GraphStore::new(graph);
    frame(&mut engine, &store);
    (engine, store, a, b)
}

fn frame(e: &mut CanvasEngine, s: &GraphStore) -> FramePlan {
    let m = e.begin_frame(s, SIZE);
    e.finish_frame(s, m, [])
}

fn pointer(x: f32, y: f32) -> PointerSample {
    PointerSample::new(
        ViewPoint::new(x, y),
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        1.0,
        1,
    )
}

fn send(e: &mut CanvasEngine, s: &mut GraphStore, i: CanvasInput) -> CanvasEffects {
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    let effects = e.dispatch(s, i, context);
    assert_eq!(effects.needs_visual_frame, e.needs_visual_frame());
    assert_eq!(effects.needs_tick, e.needs_tick());
    assert_eq!(
        e.diagnostics().needs_tick.needs_visual_frame(),
        e.needs_visual_frame()
    );
    effects
}

fn key(c: char) -> CanvasInput {
    let mut mods = ModifiersState::default();
    mods.secondary = true;
    CanvasInput::Key(KeySample::new(LogicalKey::Char(c), mods))
}

fn tick(e: &mut CanvasEngine, s: &mut GraphStore, dt_secs: f32) -> CanvasEffects {
    send(e, s, CanvasInput::Tick { dt_secs })
}

fn drain(e: &mut CanvasEngine, s: &mut GraphStore) {
    for _ in 0..120 {
        if !e.needs_visual_frame() {
            break;
        }
        assert!(tick(e, s, 0.016).redraw);
    }
    assert!(!e.needs_tick() && !e.needs_visual_frame());
    assert!(!tick(e, s, 0.016).redraw);
}

fn wheel(smoothed: bool) -> CanvasInput {
    CanvasInput::Wheel(
        WheelSample::new(
            ViewPoint::new(150.0, 120.0),
            ViewDelta::new(0.0, 40.0),
            ModifiersState::default(),
            SIZE,
        )
        .with_source(WheelSource::MouseWheel)
        .with_pre_smoothed(smoothed),
    )
}

#[test]
fn defaults_and_decay_are_defined_at_the_boundaries() {
    for p in [CanvasProfile::mindmap(), CanvasProfile::mindmap_derived()] {
        assert_eq!(p.motion, MotionProfile::fluid());
    }
    for p in [
        CanvasProfile::workflow(),
        CanvasProfile::shader_graph(),
        CanvasProfile::spatial_hypertext(),
    ] {
        assert_eq!(p.motion, MotionProfile::snappy());
    }
    assert_eq!(
        MotionProfile::fluid().effective(true),
        MotionProfile::instant()
    );
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(exp_decay_factor(bad, 0.1), 0.0);
        assert_eq!(exp_decay_factor(0.1, bad), 1.0);
    }
    assert!((exp_decay_factor(0.1, 0.1) - 0.63212055).abs() < 1e-6);
}

#[test]
fn hover_is_paint_only_interruptible_and_finitely_idle() {
    let (mut e, mut s, a, b) = scene();
    drain(&mut e, &mut s);
    let enter = send(
        &mut e,
        &mut s,
        CanvasInput::PointerMove(pointer(140.0, 120.0)),
    );
    assert!(!enter.needs_tick && enter.needs_visual_frame);
    let f = frame(&mut e, &s);
    assert_eq!(
        f.foreground_nodes
            .iter()
            .find(|n| n.id == a)
            .unwrap()
            .hover_progress,
        0.0
    );
    let t = tick(&mut e, &mut s, 0.02);
    assert!(t.redraw);
    assert_eq!(
        t.events
            .iter()
            .find_map(|event| if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }),
        None
    );
    let f = frame(&mut e, &s);
    let item = f.foreground_nodes.iter().find(|n| n.id == a).unwrap();
    assert!(item.accepts_canonical_measurement());
    let h = item.hover_progress;
    assert!(h > 0.0 && h < 1.0);
    send(&mut e, &mut s, CanvasInput::PointerLeave);
    assert_eq!(
        frame(&mut e, &s)
            .foreground_nodes
            .iter()
            .find(|n| n.id == a)
            .unwrap()
            .hover_progress,
        h
    );
    drain(&mut e, &mut s);
    assert_eq!(
        frame(&mut e, &s)
            .foreground_nodes
            .iter()
            .find(|n| n.id == a)
            .unwrap()
            .hover_progress,
        0.0
    );
    e.set_emphasis_mode(EmphasisMode::Custom {
        nodes: [a].into_iter().collect(),
        edges: Default::default(),
    });
    assert!(e.needs_visual_frame() && !e.needs_tick());
    assert_eq!(
        frame(&mut e, &s)
            .foreground_nodes
            .iter()
            .find(|n| n.id == b)
            .unwrap()
            .emphasis_dim,
        0.0
    );
    tick(&mut e, &mut s, 0.02);
    let f = frame(&mut e, &s);
    assert!(
        (0.0..1.0).contains(
            &f.foreground_nodes
                .iter()
                .find(|n| n.id == b)
                .unwrap()
                .emphasis_dim
        )
    );
    drain(&mut e, &mut s);
    assert_eq!(
        frame(&mut e, &s)
            .foreground_nodes
            .iter()
            .find(|n| n.id == b)
            .unwrap()
            .emphasis_dim,
        1.0
    );
}

#[test]
fn atomic_motion_disable_preserves_semantics() {
    for reduced in [false, true] {
        let (mut e, mut s, a, _) = scene();
        e.toggle_view_collapsed(&s, a);
        assert!(!e.needs_tick() && e.needs_visual_frame());
        send(
            &mut e,
            &mut s,
            CanvasInput::PointerMove(pointer(140.0, 120.0)),
        );
        assert!(
            e.diagnostics().needs_tick.optical_animation
                && e.diagnostics().needs_tick.exit_ghost_animation
        );
        e.set_zoom(SIZE, 1.2, Some(ViewportTransition::FAST));
        if reduced {
            e.set_reduce_motion(true);
        } else {
            e.set_motion_profile(MotionProfile::instant());
        }
        assert_eq!(e.viewport().zoom, 1.2);
        let f = frame(&mut e, &s);
        assert!(f.exiting_nodes.is_empty() && f.exiting_edges.is_empty());
        assert!(!e.needs_visual_frame());
        e.toggle_view_collapsed(&s, a);
        assert!(!e.needs_visual_frame());
    }
}
#[test]
fn wheel_accumulates_for_both_curves_and_wakes_reject_stale_timers() {
    for transition in [ViewportTransition::FAST, ViewportTransition::SPRING] {
        let (mut e, mut s, _, _) = scene();
        let mut motion = e.profile().motion;
        motion.wheel_zoom_smoothing = Some(transition);
        e.set_motion_profile(motion);
        assert!(send(&mut e, &mut s, wheel(false)).needs_tick);
        let first = e.viewport_destination().zoom;
        send(&mut e, &mut s, wheel(false));
        assert!((e.viewport_destination().zoom - first * first).abs() < 1e-5);
        assert!(!send(&mut e, &mut s, wheel(true)).needs_tick);
        assert_eq!(e.viewport().zoom, first);
        let old = e.pending_viewport_settle_wake().unwrap();
        assert_eq!(old.document, e.document_key());
        send(&mut e, &mut s, wheel(true));
        let new = e.pending_viewport_settle_wake().unwrap();
        assert!(new.generation > old.generation);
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
        assert_eq!(e.pending_viewport_settle_wake(), Some(new));
        assert!(
            e.on_viewport_settle_timer_elapsed_for(new.generation)
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::ViewportSettled(_)))
        );
        let mut p = pointer(300.0, 300.0);
        p.button = PointerButton::Middle;
        let before = e.viewport();
        send(&mut e, &mut s, CanvasInput::PointerDown(p));
        send(&mut e, &mut s, CanvasInput::PointerUp(p));
        assert_eq!(e.viewport(), before);
        assert_eq!(e.viewport_motion_kind(), ViewportMotionKind::Idle);
        assert!(e.pending_viewport_settle_wake().is_none());
    }
}

#[test]
fn deletion_reprojects_and_undo_reattaches_only_in_the_same_document() {
    let (mut e, mut s, _, b) = scene();
    e.command(
        &mut s,
        vec![GraphChange::Delete {
            nodes: vec![b],
            edges: vec![],
        }],
    );
    let f = frame(&mut e, &s);
    assert_eq!(f.exiting_nodes.len(), 1);
    assert_eq!(f.exiting_edges.len(), 1);
    let ghost = f.exiting_nodes[0];
    assert_eq!(ghost.reason, ExitGhostReason::Deleted);
    assert_eq!(ghost.id, b);
    assert!(!e.needs_tick() && e.needs_visual_frame());
    tick(&mut e, &mut s, 0.04);
    e.set_viewport(ViewportTransform::new(point(10.0, 20.0), 1.3).unwrap());
    let f = frame(&mut e, &s);
    let moved = f.exiting_nodes[0];
    assert_eq!(moved.canvas_rect, ghost.canvas_rect);
    assert_eq!(
        moved.screen_top_left,
        ghost
            .canvas_rect
            .origin
            .to_view_point(e.viewport())
            .unwrap()
    );
    assert!(moved.opacity < 1.0 && moved.scale < 1.0);
    let progress = 0.04 / e.profile().motion.exit_ghost.duration_secs;
    assert!((moved.opacity - (1. - progress).powi(2)).abs() < 0.001);
    assert_eq!(moved.opacity, f.exiting_edges[0].opacity);
    send(&mut e, &mut s, key('z'));
    let f = frame(&mut e, &s);
    assert!(f.exiting_nodes.is_empty() && f.exiting_edges.is_empty());
    assert!(f.foreground_nodes.iter().any(|n| n.id == b));
    send(&mut e, &mut s, key('y'));
    assert_eq!(frame(&mut e, &s).exiting_nodes.len(), 1);
    s.replace_graph(Graph::new()).unwrap();
    let f = frame(&mut e, &s);
    assert!(f.exiting_nodes.is_empty() && f.exiting_edges.is_empty());
    assert!(!e.needs_visual_frame());
}

#[test]
fn centered_container_reverses_at_the_displayed_rect() {
    let mut g: Graph = Graph::new();
    let container = g.add_node(
        card(300.0, 250.0)
            .with_origin((0.5, 0.5))
            .with_fixed_size(CanvasSize::new(400.0, 300.0))
            .with_is_container(true),
    );
    let member = g.add_node(card(180.0, 200.0).with_container(container));
    let outside = g.add_node(card(650.0, 100.0));
    g.add_edge(Edge::between_nodes(member, outside));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    e.set_collapsed_container_size(&s, container, Some(CanvasSize::new(180.0, 36.0)));
    let mut last = CanvasSize::new(400.0, 300.0);
    for collapse in [true, false, true, false, true] {
        assert!(e.set_view_container_collapsed(&s, container, Some(collapse)));
        for step in 0..4 {
            let f = frame(&mut e, &s);
            let n = f
                .foreground_nodes
                .iter()
                .find(|n| n.id == container)
                .unwrap();
            assert_eq!(n.screen_top_left, ViewPoint::new(100.0, 100.0));
            assert!(n.animating_size && !n.accepts_canonical_measurement());
            let r = e
                .view()
                .effective_node_rect(container, &f.presentation)
                .unwrap();
            assert_eq!(n.known_size, r.size);
            assert_eq!(r.origin, point(100.0, 100.0));
            if step == 0 {
                assert_eq!(last, r.size);
            }
            if collapse {
                let edge = &f.edge_plan.resting_edges[0];
                assert!(edge.proxied);
                assert_eq!(edge.effective_source, container);
                assert!(matches!(edge.path, EdgePathRef::Dynamic(_)));
                let path = f.edge_plan.path(edge, e.view()).unwrap();
                assert_eq!(
                    path.commands[0],
                    PathCommand::MoveTo(point(r.right(), r.top() + r.size.height * 0.5))
                );
                assert_eq!(
                    f.hit_plan.pick(
                        e.view(),
                        &s,
                        ViewPoint::new(r.right() - 10.0, r.top() + 10.0)
                    ),
                    HitTarget::Node(container)
                );
            }
            assert!((36.0..=300.0).contains(&r.size.height));
            assert!((180.0..=400.0).contains(&r.size.width));
            last = r.size;
            if step < 3 {
                tick(&mut e, &mut s, 0.015);
            }
        }
    }
    drain(&mut e, &mut s);
    assert_eq!(
        frame(&mut e, &s)
            .foreground_nodes
            .iter()
            .find(|n| n.id == container)
            .unwrap()
            .known_size,
        CanvasSize::new(180.0, 36.0)
    );
}

#[test]
fn long_stalls_advance_one_bounded_step_and_profile_changes_keep_flights() {
    let (mut e, mut s, _, _) = scene();
    e.set_zoom(SIZE, 2.0, Some(ViewportTransition::SPRING));
    let mut reference = e.clone();
    e.set_motion_profile(MotionProfile::fluid());
    tick(&mut e, &mut s, 5.0);
    tick(&mut reference, &mut s, 0.05);
    assert_eq!(e.viewport(), reference.viewport());
    assert!(e.needs_tick());
    drain(&mut e, &mut s);
}

#[test]
fn final_sample_handoff_and_second_drag_preserve_the_document_baseline() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100.0, 100.0));
    let b = graph.add_node(card(420.0, 100.0));
    let mut s = GraphStore::new(graph);
    let mut profile = CanvasProfile::mindmap();
    profile.gestures.alignment_snap_px = None;
    let mut e = CanvasEngine::new(profile);
    frame(&mut e, &s);
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerDown(pointer(140.0, 120.0)),
    );
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerMove(pointer(210.0, 240.0)),
    );
    e.set_drag_preview_overrides([(b, point(500.0, 200.0))], true);
    tick(&mut e, &mut s, 0.02);
    let sibling = e.presented_pos(b).unwrap();
    assert_ne!(sibling, point(420.0, 100.0));
    let f = frame(&mut e, &s);
    assert!(f.drop_preview_opacity > 0.0 && f.drop_preview_opacity < 1.0);
    assert!(
        f.foreground_nodes
            .iter()
            .find(|n| n.id == a)
            .unwrap()
            .drag_elevation
            > 0.0
    );
    let end = point(360.0, 300.0);
    let effects = e.dispatch_with_drop_handler(
        &mut s,
        CanvasInput::PointerUp(pointer(240.0, 250.0)),
        InputContext::default(),
        |store, _, request| {
            let mut batch = request.default_batch;
            batch.changes = vec![GraphChange::MoveNodes(vec![(a, end)])];
            DropCommitOutcome::from_apply(store.apply_change_batch(&batch), true)
        },
    );
    assert!(effects.needs_tick);
    assert_eq!(s.graph().nodes[&a].pos, end);
    assert_eq!(e.presented_pos(a), Some(point(200.0, 230.0)));
    assert_eq!(e.presented_pos(b), Some(sibling));
    tick(&mut e, &mut s, 0.02);
    let midway = e.presented_pos(a).unwrap();
    assert!(midway.x > 200.0 && midway.x < end.x);
    frame(&mut e, &s);
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerDown(pointer(midway.x + 40.0, midway.y + 20.0)),
    );
    // A tick between press and activation must not rewind the spring to press time.
    tick(&mut e, &mut s, 0.008);
    let at_activation = e.presented_pos(a).unwrap();
    let next = pointer(midway.x + 70.0, midway.y + 20.0);
    send(&mut e, &mut s, CanvasInput::PointerMove(next));
    let current = e.presented_pos(a).unwrap();
    assert!(current.distance_to(at_activation + point(30.0, 0.0)) < 0.001);
    assert_eq!(s.graph().nodes[&a].pos, end);
    assert_eq!(
        frame(&mut e, &s)
            .foreground_nodes
            .iter()
            .find(|n| n.id == a)
            .unwrap()
            .pos,
        current
    );
    send(&mut e, &mut s, CanvasInput::PointerUp(next));
    assert!(s.graph().nodes[&a].pos.distance_to(end + point(30.0, 0.0)) < 0.001);
    drain(&mut e, &mut s);
    let before = e.presented_pos(a);
    send(&mut e, &mut s, key('z'));
    assert_eq!(e.presented_pos(a), before);
    assert!(e.needs_tick());
    drain(&mut e, &mut s);
    assert_eq!(e.presented_pos(a), Some(end));
}

#[test]
fn escape_returns_preview_without_moving_drop_probes() {
    let (mut e, mut s, _, b) = scene();
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerDown(pointer(140.0, 120.0)),
    );
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerMove(pointer(245.0, 270.0)),
    );
    let ghost = point(490.0, 180.0);
    e.set_drag_preview_overrides([(b, ghost)], false);
    send(
        &mut e,
        &mut s,
        CanvasInput::Key(KeySample::new(
            LogicalKey::Escape,
            ModifiersState::default(),
        )),
    );
    assert_eq!(e.presented_pos(b), Some(ghost));
    assert_eq!(e.drop_probe_pos(b), Some(point(400.0, 100.0)));
    tick(&mut e, &mut s, 0.02);
    assert!(e.presented_pos(b).unwrap().x < ghost.x);
    drain(&mut e, &mut s);
    assert_eq!(e.presented_pos(b), e.drop_probe_pos(b));
}

#[test]
fn measured_zoom_freeze_survives_optical_ticks_and_ghost_expiry() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("card", point(100.0, 100.0), ()));
    let b = g.add_node(card(400.0, 100.0));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let size = CanvasSize::new(100.0, 60.0);
    let m = e.begin_frame(&s, SIZE);
    e.finish_frame(
        &s,
        m,
        [NodeMeasurement::new(a, size, PortMeasurement::Empty)],
    );
    e.command(
        &mut s,
        vec![GraphChange::Delete {
            nodes: vec![b],
            edges: vec![],
        }],
    );
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerMove(pointer(130.0, 120.0)),
    );
    send(&mut e, &mut s, wheel(true));
    let wake = e.pending_viewport_settle_wake().unwrap();
    for _ in 0..12 {
        assert!(!e.needs_tick());
        let m = e.begin_frame(&s, SIZE);
        assert!(m.foreground_nodes[0].zoom_measurement_frozen);
        assert!(!m.foreground_nodes[0].accepts_canonical_measurement());
        e.finish_frame(
            &s,
            m,
            [NodeMeasurement::new(
                a,
                CanvasSize::new(999.0, 500.0),
                PortMeasurement::Empty,
            )],
        );
        assert_eq!(e.view().node_size(a), Some(size));
        tick(&mut e, &mut s, 0.05);
        assert_eq!(e.pending_viewport_settle_wake(), Some(wake));
    }
    assert!(!e.needs_visual_frame());
    e.on_viewport_settle_timer_elapsed_for(wake.generation);
    assert!(frame(&mut e, &s).foreground_nodes[0].accepts_canonical_measurement());
}

#[test]
fn branch_ghosts_never_hit_and_reverse_without_a_spawn_jump() {
    let (mut e, mut s, a, b) = scene();
    e.set_view_collapsed(&s, a, Some(true));
    let f = frame(&mut e, &s);
    assert_eq!(f.exiting_nodes[0].reason, ExitGhostReason::BranchFold);
    assert_eq!(
        f.hit_plan.pick(e.view(), &s, ViewPoint::new(430.0, 120.0)),
        HitTarget::Background
    );
    tick(&mut e, &mut s, 0.04);
    e.set_view_collapsed(&s, a, Some(false));
    let f = frame(&mut e, &s);
    assert!(f.exiting_nodes.is_empty());
    assert_eq!(e.presented_pos(b), Some(point(400.0, 100.0)));
    e.set_focus_root(&s, Some(b));
    let f = frame(&mut e, &s);
    assert_eq!(f.exiting_nodes[0].reason, ExitGhostReason::FocusHoist);
    assert!(!e.is_viewport_moving());
    e.fit_view(&s, e.viewport_size(), 20., Some(ViewportTransition::FAST));
    assert!(e.is_viewport_moving());
}

#[test]
fn stroke_interpolation_is_opt_in_and_bounded() {
    let opts = EdgeVisualOptions::default();
    let base = resolve_edge_visual_spec(opts).unwrap();
    let hovered = resolve_edge_visual_spec(opts.with_role(EdgeVisualRole::Hovered)).unwrap();
    let half = resolve_edge_visual_spec(opts.with_hover_progress(0.5)).unwrap();
    assert_eq!(half.width_px, (base.width_px + hovered.width_px) * 0.5);
    assert_eq!(half.halo_alpha, hovered.halo_alpha * 0.5);
    let dim = resolve_edge_visual_spec(opts.with_role(EdgeVisualRole::Dimmed)).unwrap();
    assert_eq!(
        resolve_edge_visual_spec(opts.with_emphasis_dim(2.0))
            .unwrap()
            .width_px,
        dim.width_px
    );
}

#[test]
fn bounded_channels_snap_excess_and_occlusion_reverses_hover() {
    let (mut e, mut s, a, _) = scene();
    let mut motion = MotionProfile::snappy();
    motion.optical.max_active_channels = 1;
    motion.exit_ghost.max_ghosts = 1;
    e.set_motion_profile(motion);
    let hover = CanvasInput::PointerMove(pointer(150.0, 120.0));
    send(&mut e, &mut s, hover.clone());
    let f = frame(&mut e, &s);
    let n = f.foreground_nodes.iter().find(|n| n.id == a).unwrap();
    assert_eq!(n.hover_progress, 0.0);
    assert_eq!(n.hover_handle_progress, 1.0);
    tick(&mut e, &mut s, 0.02);
    e.set_occluders(&[ViewRect::new(
        ViewPoint::new(100.0, 100.0),
        ViewSize::new(100.0, 60.0),
    )]);
    assert!(e.needs_visual_frame());
    drain(&mut e, &mut s);
    e.set_occluders(&[]);
    motion.optical.hover_tau_secs = 0.0;
    e.set_motion_profile(motion);
    send(&mut e, &mut s, hover);
    assert!(!e.needs_visual_frame());
    e.toggle_view_collapsed(&s, a);
    let f = frame(&mut e, &s);
    assert_eq!(f.exiting_nodes.len() + f.exiting_edges.len(), 1);
    drain(&mut e, &mut s);
}

#[test]
fn switching_document_rejects_old_wakes_and_external_deletion_uses_previous_frame() {
    let (mut e, mut s, _, b) = scene();
    send(&mut e, &mut s, wheel(true));
    let first = e.pending_viewport_settle_wake().unwrap();
    let mut next = GraphStore::new(s.graph().clone());
    e.sync(&next);
    send(&mut e, &mut next, wheel(true));
    let current = e.pending_viewport_settle_wake().unwrap();
    assert!(current.generation > first.generation);
    e.on_viewport_settle_timer_elapsed_for(first.generation);
    assert_eq!(e.pending_viewport_settle_wake(), Some(current));
    frame(&mut e, &next);
    let batch = ChangeBatch::new(vec![GraphChange::Delete {
        nodes: vec![b],
        edges: vec![],
    }]);
    assert!(matches!(
        next.apply_change_batch(&batch),
        ApplyOutcome::Applied(_)
    ));
    e.sync(&next);
    let f = frame(&mut e, &next);
    assert_eq!(f.exiting_nodes[0].id, b);
    assert_eq!(f.exiting_edges.len(), 1);
    assert!(next.undo());
    e.sync(&next);
    assert!(frame(&mut e, &next).exiting_nodes.is_empty());
}

#[test]
fn edge_hover_and_edge_only_deletion_have_no_physical_motion() {
    let (mut engine, mut store, _, _) = scene();
    let initial = frame(&mut engine, &store);
    let edge = &initial.edge_plan.resting_edges[0];
    let id = edge.authored_edge().unwrap();
    let path = initial
        .edge_plan
        .path(edge, engine.view())
        .unwrap()
        .to_owned();
    let p = path.label.point;
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(p.x, p.y)),
    );
    assert!(engine.needs_visual_frame() && !engine.needs_tick());
    tick(&mut engine, &mut store, 0.025);
    let f = frame(&mut engine, &store);
    let hovered = &f.edge_plan.elevated_edges[0];
    assert!(hovered.hovered && hovered.hover_progress > 0.0 && hovered.hover_progress < 1.0);
    engine.command(&mut store, vec![GraphChange::Disconnect(id)]);
    let f = frame(&mut engine, &store);
    assert!(f.exiting_nodes.is_empty());
    assert_eq!(*f.exiting_edges[0].path, path);
    assert_eq!(f.exiting_edges[0].view_edge, ViewEdgeId::Authored(id));
    assert!(engine.needs_visual_frame() && !engine.needs_tick());
    drain(&mut engine, &mut store);
    assert!(frame(&mut engine, &store).exiting_edges.is_empty());
}

#[test]
fn resize_settlement_replaces_wheel_deadlines_and_coalesces_with_flights() {
    let (mut e, mut s, _, _) = scene();
    assert_eq!(e.pending_viewport_settle_wake(), None);
    assert!(!e.is_viewport_moving());
    let wide = ViewSize::new(950., 620.);
    e.set_viewport_size(wide);
    let resize = e.pending_viewport_settle_wake().unwrap();
    assert!(e.is_viewport_moving() && !e.needs_tick());
    e.set_viewport_size(wide);
    assert_eq!(e.pending_viewport_settle_wake(), Some(resize));
    send(&mut e, &mut s, wheel(true));
    let wheel = e.pending_viewport_settle_wake().unwrap();
    e.set_viewport_size(wide);
    let final_wake = e.pending_viewport_settle_wake().unwrap();
    assert!(resize.generation < wheel.generation && wheel.generation < final_wake.generation);
    assert_eq!(
        e.on_viewport_settle_timer_elapsed_for(wheel.generation)
            .events
            .iter()
            .find_map(|event| if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }),
        None
    );
    let Some(done) = e
        .on_viewport_settle_timer_elapsed_for(final_wake.generation)
        .events
        .iter()
        .find_map(|event| {
            if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }
        })
    else {
        panic!("resize did not settle")
    };
    assert_eq!(
        (done.viewport, done.viewport_size, done.lod),
        (e.viewport(), wide, e.lod())
    );
    assert!(!e.is_viewport_moving());
    e.set_zoom(SIZE, 2., Some(ViewportTransition::FAST));
    assert!(e.needs_tick() && e.pending_viewport_settle_wake().is_none());
    let mut settlements = Vec::new();
    for _ in 0..24 {
        if let Some(value) = tick(&mut e, &mut s, 0.02).events.iter().find_map(|event| {
            if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }
        }) {
            settlements.push(value);
        }
    }
    assert_eq!(settlements.len(), 1);
    assert_eq!(settlements[0].viewport_size, SIZE);
    assert_eq!(settlements[0].viewport.zoom, 2.);
    e.set_viewport_settle_delay_secs(0.);
    e.set_viewport_size(wide);
    assert!(!e.is_viewport_moving());
    let wake = e.pending_viewport_settle_wake().unwrap();
    assert_eq!(wake.delay_secs, 0.0);
    let immediate = e.on_viewport_settle_timer_elapsed_for(wake.generation);
    assert!(
        matches!(immediate.events.iter().find_map(|event|if let CanvasEvent::ViewportSettled(value)=event{Some(*value)}else{None}), Some(v) if v.viewport_size == wide)
    );
    assert_eq!(
        tick(&mut e, &mut s, 0.01).events.iter().find_map(|event| {
            if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }
        }),
        None
    );
}

#[test]
fn invalid_springs_cancel_each_existing_channel() {
    let id = NodeId::from_u64(1);
    for (response_secs, damping_ratio) in [
        (0., 1.),
        (-1., 1.),
        (f32::NAN, 1.),
        (f32::INFINITY, 1.),
        (1., 0.),
        (1., -1.),
        (1., f32::NAN),
        (1., f32::INFINITY),
    ] {
        let mut animator = LayoutAnimator::default();
        let sizes = (CanvasSize::new(20., 20.), CanvasSize::new(80., 80.));
        assert!(animator.animate_node(id, point(0., 0.), point(50., 50.)));
        assert!(animator.animate_size(id, sizes.0, sizes.1));
        animator.curve = LayoutMotionCurve::Spring {
            response_secs,
            damping_ratio,
        };
        assert!(!animator.animate_node(id, point(0., 0.), point(50., 50.)));
        assert!(!animator.animate_size(id, sizes.0, sizes.1));
        assert!(!animator.is_active());
    }
}

#[test]
fn instant_preset_allows_camera_override_and_snap_effects_are_delivered_once() {
    for mode in 0..3 {
        let (mut e, _, _, _) = scene();
        let mut motion = MotionProfile::instant();
        assert!(motion.is_instant());
        motion.camera = ViewportTransition::SPRING;
        assert!(!motion.is_instant() && motion.effective(true).is_instant());
        e.set_motion_profile(motion);
        e.set_zoom(SIZE, 1.5, Some(e.effective_motion().camera));
        assert!(e.needs_tick());
        let effects = match mode {
            0 => e.set_motion_profile_with_effects(MotionProfile::instant()),
            _ => {
                if mode == 1 {
                    e.set_motion_profile(MotionProfile::instant());
                } else {
                    e.set_reduce_motion(true);
                }
                let wake = e.pending_viewport_settle_wake().unwrap();
                assert_eq!(wake.delay_secs, 0.);
                e.on_viewport_settle_timer_elapsed_for(wake.generation)
            }
        };
        assert!(
            matches!(effects.events.iter().find_map(|event|if let CanvasEvent::ViewportSettled(value)=event{Some(*value)}else{None}), Some(v) if v.viewport.zoom == 1.5)
        );
        assert_eq!(
            effects
                .events
                .iter()
                .filter(|event| matches!(event, CanvasEvent::ViewportChanged { .. }))
                .count(),
            1
        );
        assert!(e.drain_pending_events().is_empty() && !e.needs_tick());
    }
}

#[test]
fn ghost_cleanup_covers_ancestor_focus_restore_and_instant_unfold() {
    for op in 0..4 {
        let (mut e, mut s, a, b) = scene();
        let saved = e.view().save_state();
        e.set_view_collapsed(&s, a, Some(true));
        tick(&mut e, &mut s, 0.04);
        assert_eq!(frame(&mut e, &s).exiting_nodes.len(), 1);
        match op {
            0 => {
                e.unfold_ancestors(&s, b);
            }
            1 => {
                e.focus_node(&s, b, 1., None);
            }
            2 => {
                e.restore_view_state(&s, saved);
            }
            _ => {
                e.set_view_collapsed_with_animation(&s, a, Some(false), false);
            }
        }
        let f = frame(&mut e, &s);
        assert!(f.exiting_nodes.is_empty() && f.exiting_edges.is_empty());
        assert!(f.foreground_nodes.iter().any(|n| n.id == b));
        if op >= 2 {
            assert!(!e.is_layout_animating());
        }
    }
}

#[test]
fn centered_container_history_and_reveal_preserve_the_displayed_corner() {
    let mut g: Graph = Graph::new();
    let parent = g.add_node(
        card(300., 250.)
            .with_origin((0.5, 0.5))
            .with_fixed_size(CanvasSize::new(400., 300.))
            .with_is_container(true),
    );
    let child = g.add_node(card(140., 140.).with_container(parent));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let displayed = |e: &mut CanvasEngine, s: &GraphStore| {
        let f = frame(e, s);
        let n = f.foreground_nodes.iter().find(|n| n.id == parent).unwrap();
        assert_eq!(n.screen_top_left, ViewPoint::new(100., 100.));
        n.known_size
    };
    let expanded = displayed(&mut e, &s);
    s.apply_changes(&[GraphChange::SetContainerCollapsed {
        node: parent,
        collapsed: true,
    }])
    .unwrap();
    let header = displayed(&mut e, &s);
    assert_ne!(header, expanded);
    for (key_name, before, after) in [('z', header, expanded), ('y', expanded, header)] {
        send(&mut e, &mut s, key(key_name));
        assert_eq!(displayed(&mut e, &s), before);
        tick(&mut e, &mut s, 0.04);
        let partial = displayed(&mut e, &s);
        assert_ne!(partial, before);
        assert_ne!(partial, after);
        if key_name == 'z' {
            drain(&mut e, &mut s);
            assert_eq!(displayed(&mut e, &s), after);
        } else {
            e.reveal_node(&s, child, RevealOptions::default(), None)
                .unwrap();
            assert_eq!(displayed(&mut e, &s), partial);
            drain(&mut e, &mut s);
            assert_eq!(displayed(&mut e, &s), expanded);
        }
    }
}

#[test]
fn immediate_fit_can_be_delivered_without_an_input_and_only_once() {
    let (mut e, mut s, _, _) = scene();
    assert!(e.fit_view(&s, SIZE, 24., None));
    let wake = e.pending_viewport_settle_wake().unwrap();
    assert_eq!(wake.delay_secs, 0.);
    assert!(!e.is_viewport_moving() && !e.needs_tick());
    let hover = send(&mut e, &mut s, CanvasInput::PointerMove(pointer(40., 50.)));
    assert_eq!(
        hover
            .events
            .iter()
            .find_map(|event| if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }),
        None
    );
    // Optical work may tick before the host checks the wake.
    assert_eq!(
        tick(&mut e, &mut s, 0.01).events.iter().find_map(|event| {
            if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }
        }),
        None
    );
    assert_eq!(e.pending_viewport_settle_wake(), Some(wake));
    let result = e.on_viewport_settle_timer_elapsed_for(wake.generation);
    assert!(
        matches!(result.events.iter().find_map(|event|if let CanvasEvent::ViewportSettled(value)=event{Some(*value)}else{None}),Some(s) if s.viewport == e.viewport() && s.viewport_size == SIZE)
    );
    assert_eq!(e.pending_viewport_settle_wake(), None);
    assert_eq!(
        e.on_viewport_settle_timer_elapsed_for(wake.generation)
            .events
            .iter()
            .find_map(|event| if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }),
        None
    );
    assert_eq!(
        tick(&mut e, &mut s, 0.01).events.iter().find_map(|event| {
            if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }
        }),
        None
    );
}

#[test]
fn resize_debounce_is_idle_and_motion_channels_are_independent() {
    let (mut e, s, a, b) = scene();
    e.set_viewport_size(ViewSize::new(910., 610.));
    let wake = e.pending_viewport_settle_wake().unwrap();
    assert_eq!(
        wake,
        ViewportSettleWake::new(e.document_key(), wake.generation, wake.delay_secs)
    );
    let presentation = e.presentation(&s);
    assert!(presentation.is_viewport_moving && presentation.is_viewport_settling);
    assert!(!presentation.is_camera_active && !e.needs_tick());
    assert!(!e.is_camera_active() && e.is_viewport_settling() && !e.is_panning());
    assert_eq!(presentation.viewport_motion_kind, ViewportMotionKind::Idle);
    let settled = e.on_viewport_settle_timer_elapsed_for(wake.generation);
    assert_eq!(
        settled.events.iter().find_map(
            |event| if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }
        ),
        Some(ViewportSettled::new(
            e.viewport(),
            ViewSize::new(910., 610.),
            e.lod()
        ))
    );
    assert!(!e.is_viewport_moving());
    e.set_drag_preview_overrides([(b, point(440., 100.))], true);
    assert!(
        e.is_drag_preview_animating()
            && !e.is_layout_transition_active()
            && e.is_layout_animating()
    );
    e.set_view_layout_overrides(a, [(a, point(140., 100.))], true);
    assert!(e.is_drag_preview_animating() && e.is_layout_transition_active());
    e.clear_drag_preview_overrides(false);
    assert!(!e.is_drag_preview_animating() && e.is_layout_transition_active());
    e.set_zoom(SIZE, 2., Some(ViewportTransition::SPRING));
    let active = e.presentation(&s);
    assert!(active.is_camera_active && active.is_viewport_moving && !active.is_viewport_settling);
}

#[test]
fn system_host_and_instant_motion_preferences_are_independent() {
    let (mut e, s, a, _) = scene();
    e.set_view_layout_overrides(a, [(a, point(150., 100.))], true);
    e.set_zoom(SIZE, 2., Some(ViewportTransition::SPRING));
    let fx = e.set_host_reduce_motion_with_effects(true);
    assert!(
        fx.redraw
            && fx
                .events
                .iter()
                .any(|ev| matches!(ev, CanvasEvent::ViewportChanged { .. }))
    );
    assert!(e.host_reduce_motion() && !e.system_reduce_motion() && e.reduce_motion());
    assert!(!e.is_layout_animating() && !e.is_camera_active() && e.is_motion_disabled());
    e.set_reduce_motion(false);
    assert!(e.is_motion_disabled() && e.effective_motion().is_instant());
    e.set_reduce_motion_with_effects(true);
    e.reset_profile_preserving_view(*e.profile());
    e.sync(&s);
    assert!(e.system_reduce_motion() && e.host_reduce_motion());
    assert_eq!(e.view().view_resting_pos(a), Some(point(150., 100.)));
    e.set_host_reduce_motion(false);
    assert!(e.is_motion_disabled());
    e.set_reduce_motion(false);
    assert!(!e.is_motion_disabled());
    e.set_motion_profile(MotionProfile::instant());
    assert!(e.is_motion_disabled() && !e.reduce_motion());
}

#[test]
fn camera_limits_retarget_live_flights_and_preserve_pointer_capture() {
    let (mut e, mut s, _, _) = scene();
    e.animate_viewport_to(
        ViewportTransform::new(point(-3000., -2000.), 3.).unwrap(),
        ViewportTransition::SPRING,
    );
    let range = ZoomRange::new(1.25, 1.75);
    assert!(e.set_zoom_range(range));
    assert!(!e.set_zoom_range(range));
    assert_eq!(e.viewport().zoom, 1.25);
    assert_eq!(e.viewport_destination().zoom, 1.75);
    let bounds = ViewportConstraints::with_world_extent(CanvasRect::new(
        point(0., 0.),
        CanvasSize::new(1000., 800.),
    ));
    assert!(e.set_camera_constraints(bounds));
    assert!(!e.set_camera_constraints(bounds));
    let target = e.viewport_destination();
    assert!(target.pan.x > -1000. && e.is_camera_active());
    for _ in 0..180 {
        if !e.is_camera_active() {
            break;
        }
        tick(&mut e, &mut s, 0.016);
        assert!((1.25..=1.75).contains(&e.viewport().zoom));
    }
    assert_eq!(e.viewport(), target);
    e.set_tool_mode(ToolMode::Hand);
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerDown(pointer(240., 200.)),
    );
    assert_eq!(e.captured_button(), Some(PointerButton::Left));
    for changed in [true, false] {
        assert_eq!(e.set_zoom_range(ZoomRange::new(0.5, 3.)), changed);
        assert_eq!(
            e.set_camera_constraints(ViewportConstraints::unconstrained()),
            changed
        );
        assert_eq!(e.set_arrow_key_mode(ArrowKeyMode::NudgeSelection), changed);
        assert_eq!(
            e.set_tab_navigation_policy(TabNavigationPolicy::Host),
            changed
        );
        assert_eq!(
            e.set_edge_crossing_policy(EdgeCrossingPolicy::subtle()),
            changed
        );
        assert_eq!(
            e.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced()),
            changed
        );
        assert_eq!(
            e.set_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard()),
            changed
        );
        assert_eq!(e.set_edge_lod_policy(EdgeLodPolicy::adaptive()), changed);
        assert_eq!(e.captured_button(), Some(PointerButton::Left));
        assert!(e.is_camera_active());
    }
}
