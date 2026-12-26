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
            if let Some(wake) = ab.wake {
                assert_eq!(wake.redraw, ab.redraw);
                assert_eq!(wake.needs_tick(), ab.needs_tick);
                assert_eq!(wake.needs_visual_frame(), ab.needs_visual_frame);
                let expected = b.wake.or(a.wake).unwrap();
                assert_eq!(
                    (wake.motion, wake.settle),
                    (expected.motion, expected.settle)
                );
            } else {
                assert!(b.wake.is_none());
                if let Some(aw) = a.wake {
                    assert!(
                        (ab.needs_tick && !aw.needs_tick())
                            || (ab.needs_visual_frame && !aw.needs_visual_frame())
                    );
                }
            }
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
    let _ = e.tick_with_handlers(&s, 0.016, None, |_, _, _, _| None);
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
        fit_container_rect(
            None,
            e.view().node_rect(&s, child).unwrap(),
            [12., 36., 12., 12.]
        )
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
    for (t, double) in [(1., false), (1.2, true)] {
        let mut sample = pointer(pos.x, pos.y);
        sample.timestamp_secs = t;
        e.dispatch(&mut s, CanvasInput::PointerDown(sample), Default::default());
        let fx = e.dispatch(&mut s, CanvasInput::PointerUp(sample), Default::default());
        assert_eq!(
            fx.events
                .iter()
                .any(|ev| matches!(ev,CanvasEvent::NodeDoubleClicked{node,..} if *node==owner)),
            double
        );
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
    use CanvasA11yElement as E;
    assert_eq!(
        default_a11y_label(E::OffscreenIndicator(&first)),
        "1 node offscreen"
    );
    assert_eq!(
        default_a11y_label(E::Connection {
            structural: false,
            source: a,
            target: b,
            source_title: Some("A"),
            target_title: Some("B"),
            selected: true
        }),
        "Edge from A to B, selected"
    );
    assert_eq!(
        default_a11y_label(E::Port {
            side: None,
            port: PortId::from_u64(5),
            label: Some("Send"),
            enabled: false
        }),
        "Send, disabled"
    );
}
fn projected_engine() -> CanvasEngine {
    let mut profile = CanvasProfile::default();
    profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    CanvasEngine::new(profile)
}
fn drag_to(e: &mut CanvasEngine, s: &mut GraphStore, start: PointerSample, end: PointerSample) {
    e.dispatch(s, CanvasInput::PointerDown(start), Default::default());
    e.dispatch(s, CanvasInput::PointerMove(end), Default::default());
}

#[test]
fn projected_blank_release_restores_the_rendered_position_with_and_without_motion() {
    for (preset, reduced) in [
        (MotionPreset::Snappy, false),
        (MotionPreset::Instant, false),
        (MotionPreset::Snappy, true),
    ] {
        let (mut s, a, _, _) = pair();
        let mut e = projected_engine();
        e.set_motion_profile(MotionProfile::for_preset(preset));
        e.set_reduce_motion(reduced);
        e.sync(&s);
        let rest = CanvasPoint::new(190., 180.);
        e.set_view_layout_overrides(a, [(a, rest)], false);
        frame(&mut e, &s);
        let stamp = DocumentStamp::of(&s);
        let end = pointer(350., 380.);
        drag_to(&mut e, &mut s, pointer(225., 205.), end);
        let rendered = |f: FramePlan| f.foreground_nodes.iter().find(|n| n.id == a).unwrap().pos;
        assert_ne!(rendered(frame(&mut e, &s)), rest);
        e.dispatch(&mut s, CanvasInput::PointerUp(end), Default::default());
        assert_eq!(
            e.is_layout_animating(),
            preset != MotionPreset::Instant && !reduced
        );
        for _ in 0..200 {
            if !e.is_layout_animating() {
                break;
            }
            e.tick(&s, 0.05);
        }
        assert!(!e.is_layout_animating());
        let f = frame(&mut e, &s);
        assert!(f.presentation.dragging_nodes.is_empty());
        assert_eq!(rendered(f), rest);
        assert_eq!(DocumentStamp::of(&s), stamp);
    }
}

#[test]
fn projected_container_keeps_expanded_bounds_and_never_commits_drag_geometry() {
    for header in [false, true] {
        let mut g: Graph = Graph::new();
        let owner = g.add_node(
            node(10.)
                .with_is_container(true)
                .with_z_index(-1)
                .with_origin((0.5, 0.5)),
        );
        let child = g.add_node(node(180.).with_container(owner).with_expand_container(true));
        let mut s = GraphStore::new(g);
        let mut e = projected_engine();
        e.set_reduce_motion(true);
        e.sync(&s);
        assert!(e.set_view_container_rect_overrides([(
            owner,
            CanvasRect::new(CanvasPoint::new(70., 30.), CanvasSize::new(500., 300.))
        )]));
        assert!(e.auto_fit_projected_containers(&s, 40.));
        let expanded = e.view().node_rect(&s, owner).unwrap();
        let folded = CanvasSize::new(96., 28.);
        e.set_collapsed_container_size(&s, owner, Some(folded));
        e.set_view_container_collapsed(&s, owner, Some(true));
        e.auto_fit_projected_containers(&s, 40.);
        assert_eq!(
            e.view().node_rect(&s, owner),
            Some(CanvasRect::new(expanded.origin, folded))
        );
        let f = frame(&mut e, &s);
        assert_eq!(
            f.backdrop_nodes
                .iter()
                .chain(&f.foreground_nodes)
                .find(|n| n.id == owner)
                .unwrap()
                .known_size,
            folded
        );
        e.set_view_container_collapsed(&s, owner, Some(false));
        assert_eq!(e.view().node_rect(&s, owner), Some(expanded));
        frame(&mut e, &s);
        let before = [owner, child].map(|id| (s.node(id).unwrap().pos, s.node(id).unwrap().sizing));
        let (target, start) = if header {
            (owner, pointer(210., 75.))
        } else {
            (child, pointer(210., 125.))
        };
        let end = pointer(410., 300.);
        drag_to(&mut e, &mut s, start, end);
        assert!(
            e.presentation(&s).dragging_nodes.contains(&target),
            "header={header}"
        );
        e.dispatch_with_drop_handler(
            &mut s,
            CanvasInput::PointerUp(end),
            Default::default(),
            |_, _, r| {
                assert!(!r.default_batch.changes.iter().any(|c| matches!(
                    c,
                    GraphChange::MoveNodes(_) | GraphChange::ResizeNode { .. }
                )));
                DropCommitOutcome::Unhandled
            },
        );
        assert_eq!(
            before,
            [owner, child].map(|id| (s.node(id).unwrap().pos, s.node(id).unwrap().sizing))
        );
    }
}

#[test]
fn remote_document_drag_never_displaces_the_projected_pane() {
    let (mut s, a, _, _) = pair();
    let mut writer = CanvasEngine::default();
    let mut reader = projected_engine();
    frame(&mut writer, &s);
    reader.sync(&s);
    let rest = CanvasPoint::new(220., 320.);
    reader.set_view_layout_overrides(a, [(a, rest)], false);
    frame(&mut reader, &s);
    let end = pointer(320., 230.);
    drag_to(&mut writer, &mut s, pointer(135., 125.), end);
    let fx = writer.dispatch(&mut s, CanvasInput::PointerUp(end), Default::default());
    let Some(ApplyOutcome::Applied(receipt)) = fx.last_apply_outcome() else {
        panic!("missing move")
    };
    assert_ne!(s.node(a).unwrap().pos, CanvasPoint::new(100., 100.));
    reader.sync_remote_receipt(&s, receipt);
    assert_eq!(reader.view().doc_pos(a), Some(s.node(a).unwrap().pos));
    assert_eq!(reader.view().view_resting_pos(a), Some(rest));
    assert_eq!(
        frame(&mut reader, &s)
            .foreground_nodes
            .iter()
            .find(|n| n.id == a)
            .unwrap()
            .pos,
        rest
    );
}

#[test]
fn custom_regions_use_stable_priority_and_host_only_commits() {
    for mut e in [CanvasEngine::default(), projected_engine()] {
        let (mut s, a, _, _) = pair();
        let region = |id, width, priority| {
            CustomDropRegion::new(
                DropRegionId(id),
                CanvasRect::new(CanvasPoint::new(250., 80.), CanvasSize::new(width, 300.)),
            )
            .with_priority(priority)
        };
        let regions = [
            region(7, 300., 3),
            region(9, 220., 3),
            region(2, 220., 3),
            region(1, 100., 2),
        ];
        assert!(e.set_custom_drop_regions(&regions));
        assert!(!e.set_custom_drop_regions(&regions));
        frame(&mut e, &s);
        let probe = |x, y| {
            evaluate_drop_zone(
                &s,
                e.view(),
                CanvasPoint::new(x, y),
                DragSubject::Node(a),
                &Default::default(),
                &Default::default(),
                e.profile().drop,
                Default::default(),
                1.,
            )
        };
        assert!(!matches!(
            probe(455., 125.).intent,
            DropIntent::CustomRegion { .. }
        ));
        let anchor = CanvasPoint::new(320., 300.);
        let intent = DropIntent::CustomRegion {
            region: DropRegionId(2),
            anchor,
        };
        assert_eq!(probe(anchor.x, anchor.y).intent, intent);
        let end = pointer(anchor.x, anchor.y);
        let stamp = DocumentStamp::of(&s);
        drag_to(&mut e, &mut s, pointer(135., 125.), end);
        let f = frame(&mut e, &s);
        let preview = f.presentation.drop_preview.unwrap();
        assert_eq!(preview.intent, intent);
        assert_eq!(preview.target_rect, Some(regions[2].rect));
        let mut paint = paint::DropPreviewScene::default();
        paint::build_drop_preview_primitives(
            &f,
            &Default::default(),
            &Default::default(),
            &mut paint,
        );
        assert!(paint.primitives.iter().any(|p| matches!(
            p,
            paint::DropPreviewPrimitive::RingRect { .. }
                | paint::DropPreviewPrimitive::DashedRect { .. }
        )));
        let mut calls = 0;
        e.dispatch_with_drop_handler(
            &mut s,
            CanvasInput::PointerUp(end),
            Default::default(),
            |_, _, r| {
                calls += 1;
                assert_eq!(r.preview.intent, intent);
                assert!(r.default_batch.is_empty());
                DropCommitOutcome::Unhandled
            },
        );
        assert_eq!(calls, 1);
        assert_eq!(DocumentStamp::of(&s), stamp);
    }
}

#[test]
fn wire_creation_follows_port_direction_origin_and_zoom_and_avoids_cards() {
    for (direction, x, side) in [
        (PortDirection::Out, 360., HandlePosition::Left),
        (PortDirection::In, 80., HandlePosition::Right),
    ] {
        let mut g: Graph = Graph::new();
        let id = g.add_node(node(180.));
        let port = g.add_port(Port::new(id, "p", direction));
        let blocker = g.add_node(node(if direction == PortDirection::Out {
            380.
        } else {
            -40.
        }));
        let mut s = GraphStore::new(g);
        let mut profile = CanvasProfile::workflow();
        profile.connection.empty_wire_drop = EmptyWireDropPolicy::EmitWireDrop;
        let mut e = CanvasEngine::new(profile);
        e.set_viewport(ViewportTransform::new(CanvasPoint::default(), 2.).unwrap());
        frame(&mut e, &s);
        let p = e.view().port_anchor(&s, port).unwrap().point;
        let end = pointer(x * 2., 260.);
        drag_to(&mut e, &mut s, pointer(p.x * 2., p.y * 2.), end);
        let fx = e.dispatch(&mut s, CanvasInput::PointerUp(end), Default::default());
        let drop = fx
            .events
            .iter()
            .find_map(|ev| {
                if let CanvasEvent::WireDropped(d) = ev {
                    Some(d)
                } else {
                    None
                }
            })
            .unwrap();
        let mut opt = WireDropPlanOptions {
            node_size: CanvasSize::new(80., 40.),
            origin: (0.5, 0.5),
            clearance_px: 20.,
            avoid_overlap: false,
        };
        let plan = plan_wire_drop_creation(&s, e.view(), drop, opt).unwrap();
        assert_eq!(plan.existing_is_source, direction == PortDirection::Out);
        assert_eq!(plan.existing_node, id);
        assert_eq!(plan.existing_port, Some(port));
        assert_eq!(plan.anchor_on_existing, EdgeAnchor::Port(port));
        assert_eq!(plan.anchor_on_new, EdgeAnchor::side(side));
        assert_eq!(
            plan.position,
            CanvasPoint::new(
                if direction == PortDirection::Out {
                    x + 50.
                } else {
                    x - 50.
                },
                130.
            )
        );
        opt.avoid_overlap = true;
        let nudged = plan_wire_drop_creation(&s, e.view(), drop, opt).unwrap();
        let rect = CanvasRect::new(nudged.position - CanvasPoint::new(40., 20.), nudged.size);
        assert!(!rect.intersects(e.view().node_rect(&s, blocker).unwrap()));
        opt.node_size.width = f32::NAN;
        assert!(plan_wire_drop_creation(&s, e.view(), drop, opt).is_none());
    }
}

#[test]
fn route_budget_is_shared_across_measurement_and_converges_without_camera_ticks() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("measured", CanvasPoint::new(50., 100.), ()));
    let mut edges = Vec::new();
    for i in 0..5 {
        let b = g.add_node(
            Node::new("target", CanvasPoint::new(500., 50. + i as f32 * 95.), ())
                .with_fixed_size(CanvasSize::new(80., 40.)),
        );
        edges.push(g.add_edge(Edge::between_nodes(a, b)));
    }
    let remote = g.add_node(node(100000.));
    let far = g.add_node(node(100300.));
    let unseen = g.add_edge(Edge::between_nodes(remote, far));
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let policy = FrameBudgetPolicy {
        max_dirty_routes_per_frame: Some(2),
        ..Default::default()
    };
    assert!(e.set_frame_budget_policy(policy));
    assert!(!e.set_frame_budget_policy(policy));
    for step in 0..5 {
        let m = e.begin_frame(&s, SIZE);
        let f = e.finish_frame(
            &s,
            m,
            [NodeMeasurement::new(
                a,
                CanvasSize::new(90., 45.),
                PortMeasurement::Empty,
            )],
        );
        assert!(f.stats.dirty_edges_resolved <= 2);
        assert_eq!(f.edge_plan.resting_edges.len(), 5);
        let waiting = edges
            .iter()
            .filter(|&&id| e.view().edge_route(id).is_none())
            .count();
        assert_eq!(e.tick_breakdown().deferred_routes, waiting > 0);
        assert_eq!(e.wake_demand().needs_visual_frame(), waiting > 0);
        assert!(!e.needs_tick());
        for item in &f.edge_plan.resting_edges {
            if e.view().edge_route(item.authored_edge().unwrap()).is_none() {
                let path = f.edge_plan.path(item, e.view()).unwrap();
                assert!(matches!(
                    path.commands[..],
                    [PathCommand::MoveTo(_), PathCommand::LineTo(_)]
                ));
            }
        }
        if step == 0 {
            assert!(waiting >= 3);
        }
        if waiting == 0 {
            break;
        }
    }
    assert!(edges.iter().all(|&id| e.view().edge_route(id).is_some()));
    assert!(e.view().edge_route(unseen).is_none());
    assert!(!e.wake_demand().needs_visual_frame());
}

#[test]
fn frame_warnings_only_count_unpublished_accepted_frames_and_rejected_mounts() {
    let (s, a, _, _) = pair();
    let mut e = CanvasEngine::default();
    let mut first = frame(&mut e, &s);
    let mut hits = FrameHits::default();
    hits.push_adornment(a, 1, first.foreground_nodes[0].screen_rect());
    assert!(e.publish_frame_hits(&mut first, hits));
    frame(&mut e, &s);
    assert!(e.frame_protocol_status().awaiting_hit_publish);
    assert_eq!(e.frame_protocol_counters(), Default::default());
    let mut old = e.begin_frame(&s, SIZE);
    let mut current = e.begin_frame(&s, SIZE);
    let mut out = FramePlan::default();
    assert_eq!(
        e.finish_frame_into(&s, &mut old, &[], &mut out),
        FinishFrameStatus::Superseded
    );
    let (other, _, _, _) = pair();
    assert_eq!(
        e.finish_frame_into(&other, &mut current, &[], &mut out),
        FinishFrameStatus::StaleSource
    );
    let c = e.frame_protocol_counters();
    assert_eq!(c.unpublished_hit_frames, 1);
    assert_eq!(c.missed_drop_label_publishes, 0);
    assert_eq!(c.stale_mounts_discarded, 2);
    assert_eq!(e.diagnostics().frame_protocol, c);
    e.reset_frame_protocol_counters();
    assert_eq!(e.frame_protocol_counters(), Default::default());
}
