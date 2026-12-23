//! External host tests for two-phase ownership, projection and effect composition.
use jellyflow::*;
const SIZE: ViewSize = ViewSize::new(800., 600.);
fn node(x: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, 100.), ()).with_fixed_size(CanvasSize::new(100., 60.))
}
fn pair() -> (GraphStore, NodeId, NodeId, EdgeId) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(node(100.));
    let b = graph.add_node(node(420.));
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    (GraphStore::new(graph), a, b, edge)
}
fn frame(engine: &mut CanvasEngine, store: &GraphStore) -> FramePlan {
    let mount = engine.begin_frame(store, SIZE);
    engine.finish_frame(store, mount, [])
}
fn pointer(x: f32, y: f32) -> PointerSample {
    PointerSample::new(
        ViewPoint::new(x, y),
        PointerButton::Left,
        Default::default(),
        SIZE,
        1.,
        1,
    )
}
#[test]
fn mount_is_bound_to_one_pane_document_and_generation() {
    let (store, a, _, _) = pair();
    let mut engine = CanvasEngine::default();
    let mut mount = engine.begin_frame(&store, SIZE);
    let mut other = engine.clone();
    assert_ne!(engine.pane_id(), other.pane_id());
    let mut out = FramePlan::default();
    assert_eq!(
        other.finish_frame_into(&store, &mut mount, &[], &mut out),
        FinishFrameStatus::Superseded
    );
    let mut cleared = mount.clone();
    cleared.clear();
    assert_eq!(
        engine.finish_frame_into(&store, &mut cleared, &[], &mut out),
        FinishFrameStatus::Superseded
    );
    assert!(engine.wake_demand().redraw);
    let measurement = NodeMeasurement::new(a, CanvasSize::new(80., 60.), PortMeasurement::Empty);
    assert_eq!(measurement.as_ref().ports, PortMeasurementRef::Empty);
    let (unrelated, _, _, _) = pair();
    assert_eq!(
        engine.finish_frame_into(&unrelated, &mut mount, &[], &mut out),
        FinishFrameStatus::StaleSource
    );
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[measurement.as_ref()], &mut out),
        FinishFrameStatus::Accepted
    );
    assert!(out.mount_accepted);
    assert!(!engine.wake_demand().redraw);
    let first = out.clone();
    let old = out.edge_plan.resting_edges[0];
    engine.begin_frame_into(&store, SIZE, &mut mount);
    let blocker = ViewRect::new(ViewPoint::default(), ViewSize::new(10., 10.));
    assert!(engine.set_occluders(&[blocker]));
    assert!(!engine.set_occluders(&[blocker]));
    assert_eq!(
        engine.finish_frame_into(&store, &mut mount, &[], &mut out),
        FinishFrameStatus::Accepted
    );
    assert!(engine.wake_demand().redraw);
    assert!(engine.diagnostics().retained_snapshot_fallbacks > 0);
    assert!(out.edge_plan.path(&old, engine.view()).is_none());
    assert!(first.edge_plan.path(&old, engine.view()).is_some());
    assert!(
        first
            .hit_plan
            .pick(engine.view(), &store, ViewPoint::default())
            != HitTarget::Occluder
    );
    assert_eq!(
        out.hit_plan
            .pick(engine.view(), &store, ViewPoint::default()),
        HitTarget::Occluder
    );
    let mut hits = engine.take_frame_hits_scratch();
    let id = OverlayId::new(5);
    let rect = ViewRect::new(ViewPoint::new(305., 80.), ViewSize::new(45., 30.));
    hits.push_overlay(id, rect, None);
    assert_eq!(
        engine
            .clone()
            .publish_frame_hits_reusing(&mut out, &mut hits),
        PublishHitsOutcome::RejectedStaleFrame
    );
    let mut stale = first;
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut stale, &mut hits),
        PublishHitsOutcome::RejectedSuperseded
    );
    assert_eq!(
        engine.publish_frame_hits_reusing(&mut out, &mut hits),
        PublishHitsOutcome::Published
    );
    assert_eq!(
        out.hit_plan.pick(engine.view(), &store, rect.origin),
        HitTarget::Overlay(id)
    );
    hits.clear();
    assert!(engine.publish_frame_hits(&mut out, hits));
    assert_ne!(
        out.hit_plan.pick(engine.view(), &store, rect.origin),
        HitTarget::Overlay(id)
    );
    let detached = engine.finish_frame(&store, mount, []);
    assert!(!detached.mount_accepted);
    assert!(matches!(
        detached.edge_plan.resting_edges[0].path,
        EdgePathRef::Dynamic(_)
    ));
    assert!(engine.hit_plan().is_some());
}
fn merged(a: &CanvasEffects, b: &CanvasEffects) -> CanvasEffects {
    let mut result = a.clone();
    result.merge(b.clone());
    result
}
#[test]
fn effects_form_an_ordered_monoid() {
    let timer = ViewportSettleWake::new(None, 7, 0.1);
    let cases: Vec<_> = (0..11)
        .map(|i| {
            let mut e = CanvasEffects::default();
            match i {
                0 => e.cursor = Some(CursorHint::Pointer),
                1 => e.cursor = Some(CursorHint::Default),
                2 => e.focus = FocusEffect::RequestCanvas,
                3 => e.focus = FocusEffect::CancelRequest,
                4 => e.capture = PointerCaptureEffect::Capture(PointerButton::Left),
                5 => e.capture = PointerCaptureEffect::Release,
                6 => {
                    let mut w = CanvasWake::default();
                    w.settle = Some(timer);
                    e.wake = Some(w);
                    e.viewport_timer = ViewportTimerAction::Schedule(timer)
                }
                7 => {
                    e.wake = Some(CanvasWake::default());
                    e.viewport_timer = ViewportTimerAction::Cancel
                }
                8 => e
                    .apply_outcomes
                    .push(ApplyOutcome::Rejected(CommitError::NoSplicePorts)),
                9 => e.apply_outcomes.push(ApplyOutcome::Noop),
                _ => {
                    e.redraw = true;
                    e.consumed = true;
                    e.needs_tick = true;
                    e.clear_text_selection = true
                }
            }
            e.events
                .push(CanvasEvent::ViewportSettled(ViewportSettled::new(
                    ViewportTransform::default(),
                    ViewSize::new(100. + i as f32, 200.),
                    NodeLod::Full,
                )));
            e
        })
        .collect();
    let identity = CanvasEffects::default();
    for a in &cases {
        assert_eq!(merged(a, &identity), *a);
        assert_eq!(merged(&identity, a), *a);
        for b in &cases {
            let ab = merged(a, b);
            assert_eq!(ab.events.len(), 2);
            assert_eq!(ab.cursor, b.cursor.or(a.cursor));
            assert_eq!(ab.wake, b.wake.or(a.wake));
            for c in &cases {
                assert_eq!(merged(&ab, c), merged(a, &merged(b, c)))
            }
        }
    }
    let mut outcomes = merged(&cases[8], &cases[9]);
    assert_eq!(outcomes.rejections().count(), 1);
    assert_eq!(outcomes.last_apply_outcome(), Some(&ApplyOutcome::Noop));
    outcomes.clear();
    assert_eq!(outcomes, identity);
    assert_eq!(
        merged(&cases[2], &cases[3]).focus,
        FocusEffect::CancelRequest
    );
    assert_eq!(
        merged(&cases[6], &cases[7]).viewport_timer,
        ViewportTimerAction::Cancel
    );
}
#[test]
fn pending_timer_is_independent_of_visual_ticks() {
    let (s, _, _, _) = pair();
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    e.set_viewport_settle_delay_secs(0.25);
    e.set_viewport_size(ViewSize::new(880., 640.));
    let first = e.take_pending_effects();
    let ViewportTimerAction::Schedule(timer) = first.viewport_timer else {
        panic!("{first:?}")
    };
    assert_eq!(
        e.take_pending_effects().viewport_timer,
        ViewportTimerAction::NoChange
    );
    e.set_animated_edges_visible(true);
    let wake = e.wake_demand();
    assert!(wake.needs_visual_frame() && !wake.needs_tick());
    assert_eq!(wake.settle, Some(timer));
    e.set_reduce_motion(true);
    assert!(!e.tick_breakdown().animated_edges);
    let done = e.on_viewport_settle_timer_elapsed_for(timer.generation);
    assert_eq!(done.viewport_timer, ViewportTimerAction::Cancel);
    assert!(matches!(
        done.events.as_slice(),
        [CanvasEvent::ViewportSettled(_)]
    ));
    assert_eq!(
        e.on_viewport_settle_timer_elapsed_for(timer.generation),
        CanvasEffects::default()
    );
    let _ = e.tick_with_handlers(&s, 0.016, None, |_, _, _, _| {});
}
#[test]
fn port_and_node_splice_matrix() {
    for left in [false, true] {
        for right in [false, true] {
            for explicit in [false, true] {
                let mut g: Graph = Graph::new();
                let a = g.add_node(node(50.));
                let b = g.add_node(node(550.));
                let mid = g.add_node(node(300.));
                let out = g.add_port(Port::new(a, "out", PortDirection::Out));
                let input = g.add_port(Port::new(b, "in", PortDirection::In));
                let mi = g.add_port(Port::new(mid, "in", PortDirection::In));
                let mo = g.add_port(Port::new(mid, "out", PortDirection::Out));
                let anchor = |use_port, id| {
                    if use_port {
                        EdgeAnchor::port(id)
                    } else {
                        EdgeAnchor::default()
                    }
                };
                let edge = g.add_edge(Edge::with_anchors(
                    a,
                    anchor(left, out),
                    b,
                    anchor(right, input),
                    (),
                ));
                let mut s = GraphStore::new(g);
                let mode = if explicit {
                    SpliceAnchorPolicy::ExplicitAnchors {
                        in_anchor: anchor(left, mi),
                        out_anchor: anchor(right, mo),
                    }
                } else {
                    SpliceAnchorPolicy::AutoCompatible
                };
                let resolved = resolve_splice_anchors(&s, edge, mid, mode, |_, _| true).unwrap();
                assert_eq!(resolved.in_anchor.port_id(), left.then_some(mi));
                assert_eq!(resolved.out_anchor.port_id(), right.then_some(mo));
                let expected = SpliceExpectation::new(
                    s.document_key(),
                    &s.edge(edge).unwrap(),
                    mid,
                    resolved.in_anchor,
                    resolved.out_anchor,
                );
                let request = DropRequest::new(
                    DropPreview::for_edge(
                        DropIntent::SpliceEdge {
                            edge,
                            canvas_pos: CanvasPoint::default(),
                        },
                        edge,
                    ),
                    vec![mid],
                    vec![mid],
                    Default::default(),
                    Default::default(),
                    None,
                    ChangeBatch::default().with_stamp(DocumentStamp::of(&s)),
                );
                let result = commit_resolved_splice_drop(&mut s, request, mode, |_, _, _| true);
                assert!(
                    matches!(result,DropCommitOutcome::Committed{ref receipt,semantic_completed:true} if verify_splice_commit(&s,receipt,&expected)),
                    "{result:?}"
                );
            }
        }
    }
}
#[test]
fn projected_blank_drop_and_container_bounds_are_view_local() {
    let mut g: Graph = Graph::new();
    let owner = g.add_node(node(20.).with_is_container(true).with_origin((0.5, 0.5)));
    let child = g.add_node(node(100.).with_container(owner));
    let s = GraphStore::new(g);
    let stamp = DocumentStamp::of(&s);
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    let mut e = CanvasEngine::new(profile);
    e.sync(&s);
    assert!(e.auto_fit_projected_containers(&s, 12.));
    assert_eq!(
        e.view().node_rect(&s, owner),
        e.view().node_rect(&s, child).unwrap().expand(12.)
    );
    assert_eq!(DocumentStamp::of(&s), stamp);
    let fitted = e.view().node_rect(&s, owner).unwrap();
    e.reset_profile_preserving_view(profile);
    e.sync(&s);
    assert_eq!(e.view().node_rect(&s, owner), Some(fitted));
    assert_eq!(e.view().view_resting_pos(owner), fitted.center());
    let (mut s, child, _, _) = pair();
    frame(&mut e, &s);
    assert!(e.view().view_container_rect_overrides().is_empty());
    let stamp = DocumentStamp::of(&s);
    let start = pointer(140., 125.);
    assert_eq!(start.pressure, None);
    let end = pointer(320., 340.);
    for input in [
        CanvasInput::PointerDown(start),
        CanvasInput::PointerMove(end),
        CanvasInput::PointerUp(end),
    ] {
        e.dispatch(&mut s, input, InputContext::default());
    }
    assert_eq!(DocumentStamp::of(&s), stamp);
    assert!(e.is_layout_animating());
    for _ in 0..200 {
        e.tick(&s, 0.05);
    }
    assert!(!e.is_layout_animating());
    assert_eq!(
        e.view().node_rect(&s, child).unwrap().origin,
        CanvasPoint::new(100., 100.)
    );
}
#[test]
fn ghost_keeps_the_last_dynamic_path_after_deletion() {
    let (mut s, a, _, edge) = pair();
    let mut e = CanvasEngine::default();
    let mut motion = e.effective_motion();
    motion.exit_ghost.enabled = true;
    e.set_motion_profile(motion);
    frame(&mut e, &s);
    let mut before = e.capture_layout_snapshot(&s);
    before.insert(a, CanvasPoint::new(30., 170.));
    assert!(e.animate_layout_from(&before, &s));
    let current = frame(&mut e, &s);
    let item = current.edge_plan.resting_edges[0];
    assert!(matches!(item.path, EdgePathRef::Dynamic(_)));
    let painted = current.edge_plan.path(&item, e.view()).unwrap().to_owned();
    let batch = ChangeBatch::new(vec![GraphChange::Delete {
        nodes: vec![],
        edges: vec![edge],
    }])
    .with_stamp(DocumentStamp::of(&s));
    assert!(matches!(
        e.apply_batch(&mut s, &batch),
        ApplyOutcome::Applied(_)
    ));
    let next = frame(&mut e, &s);
    assert_eq!(*next.exiting_edges[0].path, painted);
    assert!(matches!(
        e.apply_batch_animated(&mut s, &batch),
        ApplyOutcome::Rejected(_)
    ));
}
#[test]
fn summary_selection_confirms_on_release_and_preserves_hierarchy() {
    let mut g: Graph = Graph::new();
    let card = |x, y| {
        Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 40.))
    };
    let root = g.add_node(card(20., 120.));
    let a = g.add_node(card(180., 20.).with_branch_parent(root, 0));
    let b = g.add_node(card(180., 220.).with_branch_parent(root, 10));
    let owner = g.add_node(card(340., 120.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let initial = DocumentStamp::of(&s);
    let plan = frame(&mut e, &s);
    let path = plan
        .edge_plan
        .bracket_path(&plan.edge_plan.summary_brackets[0])
        .unwrap()
        .to_owned();
    let pos = flatten_edge_path(&path, Default::default())
        .unwrap()
        .segments
        .iter()
        .filter_map(|seg| plan.viewport.screen_point_for_canvas(seg.from))
        .find(|p| plan.hit_plan.pick(e.view(), &s, *p) == HitTarget::SummaryBracket(owner))
        .unwrap();
    for (modifiers, selected) in [
        (ModifiersState::default(), true),
        (ModifiersState::new(false, false, true, false, true), false),
        (ModifiersState::new(true, false, false, false, false), true),
    ] {
        let mut sample = pointer(pos.x, pos.y);
        sample.modifiers = modifiers;
        let before = e.view().selection().clone();
        e.dispatch(&mut s, CanvasInput::PointerDown(sample), Default::default());
        assert_eq!(*e.view().selection(), before);
        e.dispatch(&mut s, CanvasInput::PointerUp(sample), Default::default());
        assert_eq!(e.view().selection().nodes.contains(&owner), selected);
        assert_eq!(e.editing_node(), None);
        frame(&mut e, &s);
    }
    assert_eq!(DocumentStamp::of(&s), initial);
}
#[test]
fn affine_projection_round_trips_nonzero_pan() {
    let t = ViewportTransform::new(CanvasPoint::new(4., -5.), 2.).unwrap();
    assert_eq!(t.to_affine_2d(), [2., 0., 0., 2., 8., -10.]);
    assert_eq!(t.to_inverse_affine_2d(), [0.5, 0., 0., 0.5, -4., 5.]);
}
#[test]
fn pending_setter_effects_survive_rejection_and_drain_once() {
    let (s, a, _, _) = pair();
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    assert!(e.set_focus_root(&s, Some(a)));
    assert!(e.set_focus_root(&s, None));
    assert_eq!(
        e.on_viewport_settle_timer_elapsed_for(u64::MAX),
        CanvasEffects::default()
    );
    let mut effects = CanvasEffects::default();
    e.take_pending_effects_into(&mut effects);
    assert!(
        matches!(effects.events.as_slice(),[CanvasEvent::FocusRootChanged{root:Some(id),..},CanvasEvent::FocusRootChanged{root:None,..}] if *id==a)
    );
    e.take_pending_effects_into(&mut effects);
    assert!(effects.events.is_empty());
    assert_eq!(effects.wake, Some(e.wake_demand()));
}

#[test]
fn measured_indicators_avoid_three_blocked_edges_and_publish_exact_hits() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(node(1600.));
    let b = g.add_node(node(2000.));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::Active {
        max_indicators: 2,
        cluster_distance_px: 0.,
        selected_only: false,
        include_containers: false,
    };
    profile.interaction.offscreen_indicator_click_policy = OffscreenIndicatorClickPolicy::EmitEvent;
    let mut engine = CanvasEngine::new(profile);
    let mut plan = frame(&mut engine, &store);
    let mut items = plan.offscreen_indicators().to_vec();
    assert_eq!(items.len(), 2);
    let rect = |x, y, w, h| ViewRect::new(ViewPoint::new(x, y), ViewSize::new(w, h));
    let safe = rect(20., 20., 760., 560.);
    let obstacles = [
        rect(20., 20., 760., 60.),
        rect(20., 520., 760., 60.),
        rect(690., 20., 90., 560.),
    ];
    let sizes = [ViewSize::new(85., 32.), ViewSize::new(60., 24.)];
    place_offscreen_indicators(safe, &mut items, &sizes, &obstacles);
    let mut hits = engine.take_frame_hits_scratch();
    for (i, item) in items.iter().enumerate() {
        let r = item.screen_rect;
        assert_eq!(r.size, sizes[i]);
        assert!(safe.contains_point(item.screen_pos));
        assert!(obstacles.iter().all(|&o| r.intersect(o).is_none()));
        assert!(
            items[..i]
                .iter()
                .all(|other| r.intersect(other.screen_rect).is_none())
        );
        hits.push_offscreen_indicator(item.representative, r);
    }
    assert!(engine.publish_frame_hits(&mut plan, hits));
    let first = items[0];
    let sample = pointer(first.screen_pos.x, first.screen_pos.y);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(sample),
        Default::default(),
    );
    let result = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(sample),
        Default::default(),
    );
    assert!(
        result
            .events
            .contains(&CanvasEvent::OffscreenIndicatorClicked {
                representative: first.representative,
                count: 1,
                includes_selected: false
            })
    );
    assert!(!engine.is_camera_active());
    let fmt: &dyn CanvasA11yFormatter = &DefaultCanvasA11yFormatter;
    assert_eq!(fmt.offscreen_indicator_label(&first), "1 node offscreen");
    assert_eq!(
        fmt.edge_label(BranchA11yContext::new(a, b, Some("A"), Some("B"), true)),
        "Edge from A to B, selected"
    );
    assert_eq!(
        fmt.port_label(PortA11yContext::new(
            PortId::from_u64(5),
            Some("Send"),
            false
        )),
        "Send, disabled"
    );
}
