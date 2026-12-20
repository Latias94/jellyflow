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
