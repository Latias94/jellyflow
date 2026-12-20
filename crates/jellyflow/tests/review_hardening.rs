use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(1000., 700.);
fn rect(x: f32, y: f32, w: f32, h: f32) -> CanvasRect {
    CanvasRect::new(CanvasPoint::new(x, y), CanvasSize::new(w, h))
}
fn pane(x: f32, y: f32, w: f32, h: f32) -> ViewRect {
    ViewRect::new(ViewPoint::new(x, y), ViewSize::new(w, h))
}
fn plan(e: &CanvasEngine, s: &GraphStore, t: CanvasRect) -> RevealPlan {
    e.plan_reveal(
        s,
        RevealTarget::CanvasRect(t),
        SIZE,
        RevealOptions::default()
            .with_margin_px(0.)
            .with_zoom_policy(RevealZoomPolicy::FitIfOversized),
    )
    .unwrap()
}
#[test]
fn fit_when_reader_sidebar_is_open() {
    let s = GraphStore::new(Graph::<()>::new());
    let mut e = CanvasEngine::default();
    e.sync(&s);
    e.set_minimap_override(Some(None), None);
    let target = rect(360., 90., 800., 190.);
    let hud = pane(700., 0., 300., 700.);
    e.set_occluders(vec![hud]);
    let a = plan(&e, &s, target);
    let b = e
        .plan_reveal(
            &s,
            RevealTarget::CanvasRect(target),
            SIZE,
            RevealOptions::default()
                .with_insets(ViewInsets::new(0., 300., 0., 0.))
                .with_margin_px(0.)
                .with_zoom_policy(RevealZoomPolicy::FitIfOversized),
        )
        .unwrap();
    assert_eq!(a.target_viewport.zoom, 0.875);
    assert_eq!(a.target_viewport.zoom, b.target_viewport.zoom);
    assert!(!a.oversized && !b.oversized);
    assert_eq!(a.outcome, RevealOutcome::Revealed);
    assert_eq!(a.remaining_clip_px, ViewSize::default());
}

#[test]
fn movement_after_constraints() {
    let s = GraphStore::new(Graph::<()>::new());
    let mut p = CanvasProfile::default();
    p.camera.constraints =
        ViewportConstraints::with_translate_extent(SIZE, rect(0., 0., 1000., 700.));
    let mut e = CanvasEngine::new(p);
    e.sync(&s);
    e.set_minimap_override(Some(None), None);
    e.set_occluders(vec![pane(700., 0., 300., 700.)]);
    let a = plan(&e, &s, rect(790., 90., 120., 100.));
    let before = e.viewport();
    e.apply_reveal(&s, &a, None);
    let applied = (e.viewport().pan.x - before.pan.x) * before.zoom;
    assert_eq!(a.pan_delta_view, a.requested_delta_view);
    assert_eq!(a.requested_delta_view.x, -210.);
    assert_eq!(a.applied_delta_view.x, applied);
    assert_eq!(applied, 0.);
    assert_eq!(a.remaining_clip_px, ViewSize::new(120., 0.));
    assert_eq!(a.outcome, RevealOutcome::Blocked);
    assert!(!a.moved && !a.oversized);
}

#[test]
fn stale_reveal_within_same_document() {
    let mut g: Graph = Graph::new();
    let n = g.add_node(
        Node::new("topic", CanvasPoint::new(1800., 50.), ())
            .with_fixed_size(CanvasSize::new(120., 80.)),
    );
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.sync(&s);
    e.set_minimap_override(Some(None), None);
    let a = e
        .plan_reveal(&s, RevealTarget::Node(n), SIZE, RevealOptions::default())
        .unwrap();
    s.transaction(|tx| tx.move_nodes([(n, CanvasPoint::new(150., 50.))]))
        .unwrap();
    assert!(!e.is_reveal_plan_fresh(&s, &a));
    e.sync(&s);
    let fresh = e
        .plan_reveal(&s, RevealTarget::Node(n), SIZE, RevealOptions::default())
        .unwrap();
    assert_ne!(a.target_viewport, fresh.target_viewport);
    assert_eq!(fresh.outcome, RevealOutcome::Unchanged);
    assert_eq!(
        e.apply_reveal_checked(&s, &a, None),
        (RevealOutcome::Stale, CanvasEffects::default())
    );
    assert_eq!(e.apply_reveal(&s, &a, None), CanvasEffects::default());
    assert_eq!(e.viewport(), fresh.target_viewport);
}

#[test]
fn distinct_labels_share_the_same_pick() {
    let mut g: Graph = Graph::new();
    let mut n = |y| {
        g.add_node(
            Node::new("topic", CanvasPoint::new(280., y), ())
                .with_fixed_size(CanvasSize::new(120., 80.)),
        )
    };
    let a = n(60.);
    let b = n(510.);
    let edge = g.add_edge(
        Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Bottom),
            b,
            EdgeAnchor::side(HandlePosition::Top),
            (),
        )
        .with_route(EdgeRoute::Straight)
        .with_label("source")
        .with_extra_label(
            EdgeLabel::new("counterpoint").with_placement(EdgeLabelPlacement::along_path(0.75)),
        ),
    );
    let mut s = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.bindings.context_menu = true;
    let mut e = CanvasEngine::new(profile);
    let m = e.begin_frame(&s, SIZE);
    let mut f = e.finish_frame(&s, m, []);
    let mut hits = FrameHits::default();
    assert_eq!(f.edge_labels.len(), 2);
    for l in &f.edge_labels {
        hits.push_label(
            l.edge,
            l.label_index,
            Some(pane(l.screen_pos.x - 70., l.screen_pos.y - 13., 140., 26.)),
        );
    }
    e.publish_frame_hits(&mut f, hits);
    for l in &f.edge_labels {
        let p = ViewPoint::new(l.screen_pos.x + 32., l.screen_pos.y);
        let hit = e.hit_plan().unwrap();
        let detail = hit.pick_detail(e.view(), &s, p);
        assert_eq!(hit.pick(e.view(), &s, p), HitTarget::Edge(edge));
        assert_eq!(detail.target, HitTarget::Edge(edge));
        assert_eq!(
            detail.part,
            CanvasPart::EdgeLabel {
                edge,
                slot: l.label_index
            }
        );
        assert_eq!(detail.bounds, hit.edge_label_bounds_at(edge, l.label_index));
        assert_eq!(detail.frame_rev, f.frame_rev);
    }

    let label = f.edge_labels[1];
    let p = ViewPoint::new(label.screen_pos.x + 32., label.screen_pos.y);
    let part = CanvasPart::EdgeLabel { edge, slot: 1 };
    let ctx = InputContext::default();
    let sample = pointer(p, 1.);
    e.dispatch(&mut s, CanvasInput::PointerMove(sample), ctx);
    assert_eq!(e.presentation(&s).hovered_part, Some(part));
    let mut right = sample;
    right.button = PointerButton::Right;
    let menu = e.dispatch(&mut s, CanvasInput::PointerDown(right), ctx);
    assert!(
        matches!(menu.events.as_slice(), [CanvasEvent::ContextMenuRequested(req)] if req.part == part)
    );
    e.dispatch(&mut s, CanvasInput::PointerDown(sample), ctx);
    let click = e.dispatch(&mut s, CanvasInput::PointerUp(sample), ctx);
    assert!(
        click
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::EdgeClicked { edge: id, .. } if *id == edge))
    );
    assert!(
        click
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::PartClicked { part: id, .. } if *id == part))
    );
    let m = e.begin_frame(&s, SIZE);
    let mut next = e.finish_frame(&s, m, []);
    assert_eq!(next.hovered_part, Some(part));
    let mut hits = FrameHits::default();
    hits.push_label(edge, 1, f.hit_plan.edge_label_bounds_at(edge, 1));
    assert!(e.publish_frame_hits(&mut next, hits));
    let second = pointer(p, 1.2);
    e.dispatch(&mut s, CanvasInput::PointerDown(second), ctx);
    let double = e.dispatch(&mut s, CanvasInput::PointerUp(second), ctx);
    assert!(double.events.iter().any(
        |event| matches!(event, CanvasEvent::PartDoubleClicked { part: id, .. } if *id == part)
    ));

    e.dispatch(&mut s, CanvasInput::PointerDown(sample), ctx);
    let m = e.begin_frame(&s, SIZE);
    let mut next = e.finish_frame(&s, m, []);
    assert!(e.publish_frame_hits(&mut next, FrameHits::default()));
    let release = e.dispatch(&mut s, CanvasInput::PointerUp(sample), ctx);
    assert_eq!(release.capture, PointerCaptureEffect::Release);
    assert!(
        release
            .events
            .iter()
            .all(|event| matches!(event, CanvasEvent::HoverChanged { .. }))
    );
    assert_eq!(next.hovered_part, None);
}

fn pointer(pos: ViewPoint, time: f64) -> PointerSample {
    PointerSample::new(
        pos,
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        time,
        1,
    )
}

#[test]
fn reveal_guard_accepts_settled_clone_and_rejects_changed_camera_or_panels() {
    let mut g: Graph = Graph::new();
    let node = g.add_node(
        Node::new("topic", CanvasPoint::new(1900., 100.), ())
            .with_fixed_size(CanvasSize::new(120., 80.)),
    );
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let m = e.begin_frame(&s, SIZE);
    e.finish_frame(&s, m, []);
    let destination = ViewportTransform::new(CanvasPoint::new(-100., 0.), 1.).unwrap();
    e.animate_viewport_to(destination, ViewportTransition::SMOOTH);
    let mut settled = e.clone();
    settled.set_reduce_motion(true);
    let (plan, _) = settled
        .reveal_node(&s, node, RevealOptions::default(), None)
        .unwrap();
    assert_eq!(plan.start_viewport(), destination);
    assert!(e.is_reveal_plan_fresh(&s, &plan));
    let mut changed = e.clone();
    changed.set_occluders(vec![pane(700., 0., 300., 700.)]);
    assert!(!changed.is_reveal_plan_fresh(&s, &plan));
    let mut changed = e.clone();
    assert!(changed.set_focus_root(&s, Some(node)));
    assert!(!changed.is_reveal_plan_fresh(&s, &plan));
    let mut changed = e.clone();
    changed.set_minimap_override(Some(None), None);
    assert!(!changed.is_reveal_plan_fresh(&s, &plan));
    let mut changed = e.clone();
    changed.set_viewport(ViewportTransform::default());
    assert!(!changed.is_reveal_plan_fresh(&s, &plan));
    assert_eq!(
        e.apply_reveal_checked(&s, &plan, None).0,
        RevealOutcome::Revealed
    );
    assert_eq!(e.viewport(), settled.viewport());
}

#[test]
fn reveal_prefers_an_unscaled_clear_strip_and_reports_partial_or_total_clip() {
    let s = GraphStore::new(Graph::<()>::new());
    let mut e = CanvasEngine::default();
    e.sync(&s);
    e.set_minimap_override(Some(None), None);
    e.set_occluders(vec![pane(100., 100., 800., 300.)]);
    let a = plan(&e, &s, rect(300., 30., 320., 180.));
    assert_eq!(a.target_viewport.zoom, 1.);
    assert_eq!(a.applied_delta_view, ViewPoint::new(0., 370.));
    assert_eq!(a.remaining_clip_px, ViewSize::default());
    e.set_occluders(vec![pane(700., 0., 300., 700.)]);
    let a = e
        .plan_reveal(
            &s,
            RevealTarget::CanvasRect(rect(360., 90., 800., 190.)),
            SIZE,
            RevealOptions::default().with_margin_px(0.),
        )
        .unwrap();
    assert_eq!(a.outcome, RevealOutcome::Partial);
    assert_eq!(a.remaining_clip_px, ViewSize::new(100., 0.));
    e.set_occluders(vec![pane(0., 0., 1000., 700.)]);
    let a = plan(&e, &s, rect(50., 90., 100., 80.));
    assert_eq!(a.outcome, RevealOutcome::Blocked);
    assert_eq!(a.remaining_clip_px, ViewSize::new(100., 80.));
}

#[test]
fn combined_pinch_keeps_one_owner_and_updates_the_camera_once() {
    let mut s = GraphStore::new(Graph::<()>::new());
    let mut e = CanvasEngine::default();
    e.set_occluders(vec![pane(700., 0., 300., 700.)]);
    let ctx = InputContext::default();
    let clear = ViewPoint::new(100., 100.);
    let covered = ViewPoint::new(800., 100.);
    let pinch = |pos, phase| {
        CanvasInput::Pinch(
            PinchSample::new(pos, 2., SIZE)
                .with_phase(phase)
                .with_pan_delta(ViewDelta::new(20., 10.)),
        )
    };
    let start = e.dispatch(&mut s, pinch(clear, GesturePhase::Start), ctx);
    assert!(matches!(
        start.events.as_slice(),
        [CanvasEvent::ViewportChanged { .. }]
    ));
    assert_eq!(e.viewport().pan, CanvasPoint::new(-40., -45.));
    assert_eq!(e.viewport().zoom, 2.);
    let update = e.dispatch(
        &mut s,
        pinch(covered, GesturePhase::Update),
        ctx.with_allow_pinch(false),
    );
    assert!(matches!(
        update.events.as_slice(),
        [CanvasEvent::ViewportChanged { .. }]
    ));
    assert_eq!(e.viewport().pan, CanvasPoint::new(-235., -67.5));
    assert_eq!(e.viewport().zoom, 4.);
    let end = PinchSample::new(covered, 1., SIZE).with_phase(GesturePhase::End);
    e.dispatch(&mut s, CanvasInput::Pinch(end), ctx);
    let before = e.viewport();
    for (pos, phase) in [
        (covered, GesturePhase::Update),
        (clear, GesturePhase::Momentum),
        (clear, GesturePhase::End),
    ] {
        assert!(!e.dispatch(&mut s, pinch(pos, phase), ctx).consumed);
        assert_eq!(e.viewport(), before);
    }
    let pan = PinchSample::new(clear, 1., SIZE).with_pan_delta(ViewDelta::new(4., 0.));
    assert!(e.dispatch(&mut s, CanvasInput::Pinch(pan), ctx).consumed);
    assert_eq!(e.viewport().pan.x, before.pan.x + 1.);
}

#[test]
fn wheel_modes_and_ownership_survive_momentum_until_end_or_cancel() {
    let mut s = GraphStore::new(Graph::<()>::new());
    let mut profile = CanvasProfile::default();
    profile.bindings = InputBindings::for_preset(InputPreset::Trackpad);
    profile.camera.wheel_zoom_smoothing_secs = 0.2;
    let mut e = CanvasEngine::new(profile);
    e.set_minimap_override(Some(Some(pane(700., 0., 300., 700.))), None);
    let ctx = InputContext::default();
    let clear = ViewPoint::new(100., 100.);
    let covered = ViewPoint::new(800., 100.);
    let wheel = |pos, phase| {
        CanvasInput::Wheel(
            WheelSample::new(pos, ViewDelta::new(4., 8.), ModifiersState::default(), SIZE)
                .with_phase(phase),
        )
    };
    e.dispatch(&mut s, wheel(clear, GesturePhase::Start), ctx);
    e.dispatch(
        &mut s,
        wheel(covered, GesturePhase::Momentum),
        ctx.with_over_occluder(true),
    );
    assert_eq!(e.viewport().pan, CanvasPoint::new(8., 16.));
    assert_eq!(e.viewport().zoom, 1.);
    e.dispatch(&mut s, wheel(covered, GesturePhase::End), ctx);
    assert!(
        !e.dispatch(&mut s, wheel(covered, GesturePhase::Update), ctx)
            .consumed
    );
    for cancel in [
        CanvasInput::WindowBlur,
        CanvasInput::FocusLost,
        CanvasInput::PointerCancel,
    ] {
        assert!(
            !e.dispatch(&mut s, wheel(clear, GesturePhase::Update), ctx)
                .consumed
        );
        e.dispatch(&mut s, cancel, ctx);
        assert!(
            e.dispatch(&mut s, wheel(clear, GesturePhase::Update), ctx)
                .consumed
        );
        assert!(
            !e.dispatch(&mut s, wheel(covered, GesturePhase::Start), ctx)
                .consumed
        );
    }
    let mut other = GraphStore::new(Graph::<()>::new());
    let mouse = WheelSample::new(
        clear,
        ViewDelta::new(0., 8.),
        ModifiersState::default(),
        SIZE,
    )
    .with_source(WheelSource::MouseWheel)
    .with_phase(GesturePhase::Momentum);
    let effects = e.dispatch(&mut other, CanvasInput::Wheel(mouse), ctx);
    assert!(effects.consumed && !effects.needs_tick);
    assert!(e.viewport().zoom > 1.);
}

#[test]
fn widget_overrides_are_independent() {
    let mut s = GraphStore::new(Graph::<()>::new());
    let mut e = CanvasEngine::default();
    let p = ViewPoint::new(90., 90.);
    let mut ctx = InputContext::default();
    ctx.over_interactive_widget = true;
    let wheel = CanvasInput::Wheel(
        WheelSample::new(p, ViewDelta::new(1., 2.), ModifiersState::default(), SIZE)
            .with_source(WheelSource::Precision),
    );
    let pinch = CanvasInput::Pinch(PinchSample::new(p, 1.2, SIZE));
    let press = CanvasInput::PointerDown(pointer(p, 1.));
    assert!(!e.dispatch(&mut s, wheel.clone(), ctx).consumed);
    assert!(
        !e.dispatch(&mut s, pinch.clone(), ctx.with_allow_wheel(true))
            .consumed
    );
    assert!(
        !e.dispatch(&mut s, press.clone(), ctx.with_allow_drag(false))
            .consumed
    );
    assert!(
        e.dispatch(&mut s, wheel, ctx.with_allow_wheel(true))
            .consumed
    );
    assert_eq!(e.viewport().pan, CanvasPoint::new(1., 2.));
    assert!(
        e.dispatch(&mut s, pinch, ctx.with_allow_pinch(true))
            .consumed
    );
    assert!(
        e.dispatch(&mut s, press, ctx.with_allow_drag(true))
            .consumed
    );
}

#[test]
fn host_layers_follow_paint_order_and_disappear_on_the_next_frame() {
    use CanvasPaintLayer::*;
    let mut g: Graph = Graph::new();
    let node = |x| {
        Node::new("card", CanvasPoint::new(x, 100.), ())
            .with_fixed_size(CanvasSize::new(100., 100.))
    };
    let backdrop = g.add_node(node(100.).with_z_index(-1));
    let front = g.add_node(node(300.));
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let m = e.begin_frame(&s, SIZE);
    let mut f = e.finish_frame(&s, m, []);
    let mut hits = FrameHits::default();
    let bounds = pane(50., 50., 500., 200.);
    hits.push_host_part(HostPartId(1), bounds, BehindBackdrop);
    assert!(e.publish_frame_hits(&mut f, hits.clone()));
    let pick = |e: &CanvasEngine, f: &FramePlan, x| {
        f.hit_plan
            .pick_detail(e.view(), &s, ViewPoint::new(x, 150.))
    };
    assert_eq!(pick(&e, &f, 150.).part, CanvasPart::Node(backdrop));
    assert_eq!(pick(&e, &f, 450.).part, CanvasPart::Host(HostPartId(1)));
    hits.push_host_part(HostPartId(2), bounds, AboveBackdrop);
    assert!(e.publish_frame_hits(&mut f, hits.clone()));
    assert_eq!(pick(&e, &f, 150.).part, CanvasPart::Host(HostPartId(2)));
    assert_eq!(pick(&e, &f, 350.).part, CanvasPart::Node(front));
    hits.push_host_part(HostPartId(3), bounds, AboveForeground);
    hits.push_host_part(
        HostPartId(4),
        pane(350., 150., f32::NAN, 2.),
        AboveForeground,
    );
    assert!(e.publish_frame_hits(&mut f, hits));
    let top = pick(&e, &f, 350.);
    assert_eq!(top.part, CanvasPart::Host(HostPartId(3)));
    assert_eq!(top.target, HitTarget::Background);
    assert_eq!(top.bounds, Some(bounds));
    assert_eq!(top.frame_rev, f.frame_rev);
    let m = e.begin_frame(&s, SIZE);
    let next = e.finish_frame(&s, m, []);
    assert!(!e.publish_frame_hits(&mut f, FrameHits::default()));
    assert_eq!(
        next.hit_plan
            .pick_detail(e.view(), &s, ViewPoint::new(350., 150.))
            .part,
        CanvasPart::Node(front)
    );
}

#[test]
fn host_clicks_are_distinct_from_background_and_cancel_on_reorder() {
    let mut s = GraphStore::new(Graph::<()>::new());
    let mut e = CanvasEngine::default();
    let publish = |e: &mut CanvasEngine, s: &GraphStore, ids: [u64; 2]| {
        let m = e.begin_frame(s, SIZE);
        let mut f = e.finish_frame(s, m, []);
        let mut hits = FrameHits::default();
        for id in ids {
            hits.push_host_part(
                HostPartId(id),
                pane(20., 20., 200., 200.),
                CanvasPaintLayer::AboveForeground,
            );
        }
        assert!(e.publish_frame_hits(&mut f, hits));
    };
    publish(&mut e, &s, [1, 2]);
    let ctx = InputContext::default();
    let p = ViewPoint::new(60., 60.);
    let part = CanvasPart::Host(HostPartId(2));
    e.dispatch(&mut s, CanvasInput::PointerMove(pointer(p, 0.)), ctx);
    assert_eq!(e.presentation(&s).hovered_part, Some(part));
    for time in [1., 1.2] {
        let sample = pointer(p, time);
        e.dispatch(&mut s, CanvasInput::PointerDown(sample), ctx);
        let events = e
            .dispatch(&mut s, CanvasInput::PointerUp(sample), ctx)
            .events;
        assert!(
            matches!(events.first(), Some(CanvasEvent::PartClicked { part: id, .. }) if *id == part)
        );
        assert_eq!(events.iter().any(|event| matches!(event, CanvasEvent::PartDoubleClicked { part: id, .. } if *id == part)), time > 1.);
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, CanvasEvent::CanvasDoubleClicked { .. }))
        );
    }
    let sample = pointer(p, 2.);
    e.dispatch(&mut s, CanvasInput::PointerDown(sample), ctx);
    publish(&mut e, &s, [2, 1]);
    let release = e.dispatch(&mut s, CanvasInput::PointerUp(sample), ctx);
    assert_eq!(release.capture, PointerCaptureEffect::Release);
    assert!(release.events.is_empty());
}

#[test]
fn adornments_and_summary_brackets_use_the_painted_frame() {
    let mut g: Graph = Graph::new();
    let node = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 40.))
    };
    let root = g.add_node(node(20., 120.));
    let a = g.add_node(node(180., 20.).with_branch_parent(root, 0));
    let b = g.add_node(node(180., 220.).with_branch_parent(root, 10));
    let owner = g.add_node(node(340., 120.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let mount = e.begin_frame(&s, SIZE);
    let mut frame = e.finish_frame(&s, mount, []);
    let mut hits = FrameHits::default();
    let bounds = pane(30., 130., 20., 20.);
    hits.push_adornment(root, 7, bounds);
    assert!(e.publish_frame_hits(&mut frame, hits));
    let pick = |point| frame.hit_plan.pick_detail(e.view(), &s, point);
    let adornment = pick(bounds.center().unwrap());
    assert_eq!(adornment.target, HitTarget::NodeAdornment(root, 7));
    assert_eq!(
        adornment.part,
        CanvasPart::NodeAdornment {
            node: root,
            slot: 7
        }
    );
    assert_eq!(adornment.bounds, Some(bounds));
    let path = &frame.edge_plan.summary_brackets[0].path;
    let flat = flatten_edge_path(path, EdgeFlattenOptions::default()).unwrap();
    assert!(flat.segments.iter().any(|segment| {
        let pos = frame
            .viewport
            .screen_point_for_canvas(segment.from)
            .unwrap();
        pick(pos).part == CanvasPart::SummaryBracket(owner)
    }));
}

#[test]
fn late_and_foreign_mounts_cannot_consume_pending_measurements() {
    let mut graph: Graph = Graph::new();
    let n = graph.add_node(Node::new("auto", CanvasPoint::new(30., 30.), ()));
    let a = GraphStore::new(graph.clone());
    let b = GraphStore::new(graph);
    let measurement = || {
        [NodeMeasurement::new(
            n,
            CanvasSize::new(235., 97.),
            PortMeasurement::Empty,
        )]
    };
    let mut engine = CanvasEngine::default();
    let old = engine.begin_frame(&a, SIZE);
    let current = engine.begin_frame(&b, SIZE);
    let mut other = engine.clone();
    assert!(
        !other
            .finish_frame(&b, current.clone(), measurement())
            .geometry_measured
    );
    assert!(
        !engine
            .finish_frame(&a, old, measurement())
            .geometry_measured
    );
    assert_eq!(engine.document_key(), Some(b.document_key()));
    assert!(
        engine
            .finish_frame(&b, current, measurement())
            .geometry_measured
    );
    let mut left = CanvasEngine::default();
    let mut right = CanvasEngine::default();
    let foreign = left.begin_frame(&a, SIZE);
    let local = right.begin_frame(&a, SIZE);
    assert_eq!(local.frame_rev(), foreign.frame_rev());
    assert!(
        !right
            .finish_frame(&a, foreign, measurement())
            .geometry_measured
    );
    assert!(right.view().measured_node_sizes().is_empty());
    assert!(
        right
            .finish_frame(&a, local, measurement())
            .geometry_measured
    );
}

#[test]
fn reveal_uses_current_geometry_and_rejects_camera_or_layout_changes() {
    let mut g: Graph = Graph::new();
    let n = g.add_node(Node::new("card", CanvasPoint::new(50., 50.), ()));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.begin_frame(&s, SIZE);
    let target = RevealTarget::Node(n);
    s.move_nodes([(n, CanvasPoint::new(2400., 50.))]).unwrap();
    assert!(
        e.plan_reveal(&s, target, SIZE, Default::default())
            .is_none()
    );
    let (p, _) = e.reveal_node(&s, n, Default::default(), None).unwrap();
    assert!(p.moved);
    let p = e.plan_reveal(&s, target, SIZE, Default::default()).unwrap();
    let mut resized = e.clone();
    resized.begin_frame(&s, ViewSize::new(300., 500.));
    assert_eq!(
        resized.apply_reveal_checked(&s, &p, None).0,
        RevealOutcome::Stale
    );
    let mut profile = *e.profile();
    profile.camera.safe_insets = ViewInsets::new(0., 100., 0., 0.);
    e.set_profile(profile);
    assert!(!e.is_reveal_plan_fresh(&s, &p));
    assert!(e.animate_layout_from(
        &[(n, CanvasPoint::new(2000., 50.))].into_iter().collect(),
        &s
    ));
    let p = e.plan_reveal(&s, target, SIZE, Default::default()).unwrap();
    let mut settled = e.clone();
    settled.set_reduce_motion(true);
    let resting = settled
        .plan_reveal(&s, target, SIZE, Default::default())
        .unwrap();
    assert!(e.is_reveal_plan_fresh(&s, &resting));
    e.dispatch(
        &mut s,
        CanvasInput::Tick { dt_secs: 0.04 },
        InputContext::default(),
    );
    assert!(!e.is_reveal_plan_fresh(&s, &p));
    assert!(!e.is_reveal_plan_fresh(&s, &resting));
}

#[test]
fn composing_reveals_cannot_revive_stale_documents_or_revisions() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(Node::new("card", CanvasPoint::new(2000., 50.), ()));
    let mut store = GraphStore::new(graph.clone());
    let other = GraphStore::new(graph);
    let plan = |s: &GraphStore| {
        let mut engine = CanvasEngine::default();
        engine.begin_frame(s, SIZE);
        engine
            .plan_reveal(s, RevealTarget::Node(node), SIZE, Default::default())
            .unwrap()
    };
    let first = plan(&store);
    let stale = RevealPlan::compose_two_phase(first.clone(), plan(&other));
    assert_eq!(stale.outcome, RevealOutcome::Stale);
    for (a, b) in [(stale.clone(), first.clone()), (first.clone(), stale)] {
        assert_eq!(
            RevealPlan::compose_two_phase(a, b).outcome,
            RevealOutcome::Stale
        );
    }
    store
        .add_node(Node::new("new", CanvasPoint::default(), ()))
        .unwrap();
    assert_eq!(
        RevealPlan::compose_two_phase(first, plan(&store)).outcome,
        RevealOutcome::Stale
    );
}

#[test]
fn peek_exits_focus_using_document_position_and_restores_compaction() {
    let mut g: Graph = Graph::new();
    let focus = g.add_node(Node::new("focus", CanvasPoint::new(50., 50.), ()));
    let outside = g.add_node(Node::new("other", CanvasPoint::new(2400., 40.), ()));
    let store = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.begin_frame(&store, SIZE);
    e.set_focus_root(&store, Some(focus));
    let compact = CanvasPoint::new(150., 100.);
    e.set_view_layout_overrides(focus, [(outside, compact)].into_iter().collect(), false);
    let options = RevealOptions::default().with_allow_exit_focus_root(true);
    let (first, _) = e
        .begin_peek_reveal(&store, RevealTarget::Node(outside), options, None)
        .unwrap();
    assert!(first.moved && first.exit_focus_root);
    assert!(e.viewport().pan.x < -1000.);
    let second = e
        .plan_reveal(&store, RevealTarget::Node(focus), SIZE, options)
        .unwrap();
    let composed = RevealPlan::compose_two_phase(first.clone(), second.clone());
    assert_eq!(composed.restore, first.restore);
    assert_eq!(composed.target_viewport, second.target_viewport);
    assert_eq!(composed.outcome, second.outcome);
    assert_eq!(
        composed.applied_delta_view.x,
        first.applied_delta_view.x + second.applied_delta_view.x
    );
    assert_eq!(composed.pan_delta_view, composed.requested_delta_view);
    assert!(!e.begin_camera_preview());
    assert!(e.end_peek_reveal(&Graph::<()>::new(), None).is_none());
    assert!(e.end_peek_reveal(&store, None).is_some());
    assert_eq!(e.view().focus_root(), Some(focus));
    assert_eq!(e.view().view_resting_pos(outside), Some(compact));
    assert!(e.begin_camera_preview());
    assert!(
        e.begin_peek_reveal(&store, RevealTarget::Node(outside), options, None)
            .is_none()
    );
}

#[test]
fn wheel_and_pinch_capture_are_independent_and_tool_switch_resets_both() {
    let mut e = CanvasEngine::default();
    let mut s = GraphStore::new(Graph::<()>::new());
    let p = ViewPoint::new(100., 100.);
    let wheel = |phase| {
        CanvasInput::Wheel(
            WheelSample::new(p, ViewDelta::new(3., 5.), Default::default(), SIZE).with_phase(phase),
        )
    };
    let blocked = InputContext::default().with_over_occluder(true);
    assert!(
        e.dispatch(&mut s, wheel(GesturePhase::Start), Default::default())
            .consumed
    );
    for phase in [GesturePhase::Start, GesturePhase::End] {
        assert!(
            !e.dispatch(
                &mut s,
                CanvasInput::Pinch(PinchSample::new(p, 2., SIZE).with_phase(phase)),
                blocked
            )
            .consumed
        );
        assert!(
            e.dispatch(&mut s, wheel(GesturePhase::Update), blocked)
                .consumed
        );
    }
    e.set_tool_mode(ToolMode::Passthrough);
    assert!(
        !e.dispatch(&mut s, wheel(GesturePhase::Update), Default::default())
            .consumed
    );
}

#[test]
fn conservative_path_bounds_and_precise_marquee_survive_cancellation() {
    let endpoint = |x, y| EdgeEndpointPosition {
        point: CanvasPoint::new(x, y),
        position: HandlePosition::Right,
    };
    let path = straight_edge_path(endpoint(-1e12, 0.), endpoint(132., 0.)).unwrap();
    assert!(path.conservative_bounds().unwrap().right() >= 132.);
    let mut graph: Graph = Graph::new();
    let card =
        |x| Node::new("card", CanvasPoint::new(x, x), ()).with_fixed_size(CanvasSize::new(8., 8.));
    let a = graph.add_node(card(-1e9));
    let b = graph.add_node(card(1e9));
    let id = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    assert!(view.edges_in_rect(&graph, rect(0., 14., 2., 2.)).is_empty());
    assert_eq!(view.edges_in_rect(&graph, rect(0., 0., 2., 2.)), [id]);
}

#[test]
fn marker_pose_rejects_nonfinite_distances_and_skips_duplicate_endpoints() {
    let a = ViewPoint::default();
    let b = ViewPoint::new(32., 0.);
    let segments = [(a, a, 0.), (a, b, 32.), (b, b, 0.)];
    let metrics = marker_metrics(EdgeMarkerKind::Bar, 1., 1.);
    assert!(!marker_metrics(EdgeMarkerKind::Arrow, 1., f32::MAX).is_visible());
    let pose =
        |start, end, tip| sample_polyline_marker_pose(&segments, start, end, tip, true, metrics);
    assert_eq!(
        pose(0., 32., 0.).unwrap().direction,
        ViewPoint::new(-1., 0.)
    );
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(pose(bad, 32., 0.).is_none());
        assert!(pose(0., bad, 0.).is_none());
        assert!(pose(0., 32., bad).is_none());
        assert!(sample_polyline_marker_pose(&[(a, b, bad)], 0., 32., 0., true, metrics).is_none());
    }
    let span = resolve_edge_stroke_interval(
        100.,
        5.,
        10.,
        1.,
        1.,
        EdgeMarkerKind::Bar,
        EdgeMarkerKind::Arrow,
    )
    .unwrap();
    assert_eq!(span.path, 0.0..100.);
    assert_eq!((span.source_tip_px, span.target_tip_px), (5., 90.));
    assert_eq!(span.shaft, 6.5..88.5);
    assert_eq!(span.progress(50.), 0.5);
}

#[test]
fn large_world_preserves_dash_budget_knockout_lengths_and_grid_phase() {
    let a = ViewPoint::new(1e9, 0.);
    let b = ViewPoint::new(1e9 + 128., 0.);
    let mut emitted = 0;
    assert!(walk_visible_stroke_runs(
        &[(a, b, 128.)],
        0.0..128.,
        pane(1e9, -4., 128., 8.),
        &[],
        Some((1., 1.)),
        0.,
        1,
        |run| {
            emitted += 1;
            assert_ne!(run[0].point, run[1].point);
        }
    ));
    assert_eq!(emitted, 1);
    let strips = knockout_polyline_spans_f64(
        &[ViewPoint::new(-1e9, 0.), a],
        &[0., 2e9],
        &[pane(-2., -1., 4., 2.)],
    );
    assert!((strips[1][0].distance_px - strips[0][1].distance_px - 4.).abs() < 1e-5);
    let [fine, _] = compute_grid_octaves(20., 1.1, false, false).unwrap();
    assert_eq!(
        grid_axis_ticks(-2e8, 1.1, 0., 80., fine.step_px, None)
            .next()
            .unwrap()
            .pos_px,
        0.
    );
    assert!(
        grid_axis_ticks(-1e-7, 1., 0., 16., 16., None)
            .next()
            .is_none()
    );
    assert!(compute_grid_octaves(f32::MAX, 1., false, true).is_none());
}

#[test]
fn shared_geometry_and_underline_rules() {
    let size = CanvasSize::new(100., 80.);
    let mut facts = NodeFacts::new(NodeId::new(), "node", CanvasPoint::new(30., 40.));
    facts.origin = (0.3, 0.5);
    let bounds = facts.bounds_checked(size).unwrap();
    assert_eq!(bounds.origin.x, (30.0 - 100.0 * f64::from(0.3_f32)) as f32);
    assert_eq!(bounds.origin.y, 0.);
    assert!(
        node_bounds_checked(
            CanvasPoint::new(f32::MAX, 0.),
            CanvasSize::new(f32::MAX, 1.),
            (0., 0.)
        )
        .is_none()
    );
    let attachment = BranchAttachment::bottom_underline(2);
    assert!(!attachment.applies_underline_at(1, true));
    assert!(!attachment.applies_underline_at(2, false));
    assert!(attachment.applies_underline_at(2, true));
}

#[test]
fn batch_layout_and_peek_preserve_overlapping_root_precedence() {
    let mut g: Graph = Graph::new();
    let mut card =
        |i| g.add_node(Node::new("node", CanvasPoint::default(), ()).with_id(NodeId::from_u64(i)));
    let (a, b, x) = (card(1), card(2), card(3));
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.begin_frame(&s, SIZE);
    let first = CanvasPoint::new(30., 30.);
    let second = CanvasPoint::new(300., 30.);
    assert!(
        e.replace_all_resting_overrides(
            [
                (a, [(x, first)].into_iter().collect()),
                (b, [(x, second)].into_iter().collect())
            ]
            .into_iter()
            .collect(),
            false
        )
    );
    assert_eq!(e.view().view_resting_pos(x), Some(second));
    e.begin_peek_reveal(&s, RevealTarget::Node(x), Default::default(), None)
        .unwrap();
    e.clear_view_layout_overrides(Some(b), false);
    assert_eq!(e.view().view_resting_pos(x), Some(first));
    e.end_peek_reveal(&s, None).unwrap();
    assert_eq!(e.view().view_resting_pos(x), Some(second));
    assert!(e.replace_all_resting_overrides(Default::default(), false));
    assert_eq!(e.view().view_resting_pos(x), Some(CanvasPoint::default()));
}
