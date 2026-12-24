//! Stage 2 regression coverage through the public host API.
use jellyflow::*;
const SIZE: ViewSize = ViewSize::new(900., 640.);
fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(100., 60.))
}
fn container(x: f32, y: f32) -> Node {
    Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::new(x, y), CanvasSize::new(400., 300.)),
        (),
    )
}
fn frame<S: GraphSource + ?Sized>(e: &mut CanvasEngine, s: &S) -> FramePlan {
    let m = e.begin_frame(s, SIZE);
    e.finish_frame(s, m, [])
}
fn sample(x: f32, y: f32) -> PointerSample {
    PointerSample::new(
        ViewPoint::new(x, y),
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        1.,
        1,
    )
}
fn send(e: &mut CanvasEngine, s: &mut GraphStore, input: CanvasInput) -> CanvasEffects {
    e.dispatch(s, input, InputContext::default())
}
fn applied(outcome: ApplyOutcome) -> ChangeReceipt {
    let ApplyOutcome::Applied(receipt) = outcome else {
        panic!("{outcome:?}")
    };
    receipt
}
fn pair() -> (Graph, NodeId, NodeId) {
    let mut g = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(500., 100.));
    (g, a, b)
}
fn project(e: &mut CanvasEngine, s: &GraphStore, id: NodeId, p: CanvasPoint) {
    e.apply_projected_scope_patch(s, id, [(id, p)], [], [], true, false);
}
#[test]
fn equal_projection_locks_and_survives_fold_restore() {
    let (g, a, b) = pair();
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.sync(&s);
    let r = e.view().coordinate_lock_rev();
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    assert!(e.view().coordinate_lock_rev() > r);
    let r = e.view().coordinate_lock_rev();
    project(&mut e, &s, a, CanvasPoint::new(100., 100.));
    assert!(e.view().coordinate_lock_rev() > r);
    let r = e.view().coordinate_lock_rev();
    let state = e.view().save_state();
    e.set_view_collapsed(&s, b, Some(true));
    assert!(
        e.replace_fold_compaction_overrides(
            [(
                b,
                [
                    (a, CanvasPoint::default()),
                    (b, CanvasPoint::new(220., 80.))
                ]
                .into_iter()
                .collect()
            )]
            .into_iter()
            .collect(),
            false
        )
    );
    assert_eq!(e.view().coordinate_lock_rev(), r);
    assert!(!e.view().is_node_projected(b));
    assert_eq!(
        e.view().view_resting_pos(a),
        Some(CanvasPoint::new(100., 100.))
    );
    e.restore_view_state(&s, state);
    assert!(e.view().fold_compaction_overrides().is_empty());
    assert!(e.view().locks_node_coordinates(a));
    assert_eq!(e.view().projected_layout_owner(a), Some(a));
    assert_eq!(
        e.view().first_locked_coordinate_write(
            &s,
            &[GraphChange::MoveNodes(vec![(a, CanvasPoint::default())])]
        ),
        Some(a)
    );
}
#[test]
fn locked_hidden_member_blocks_carry_and_projected_container_resize() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(container(0., 0.).with_container_collapsed(true));
    let child = g.add_node(card(50., 70.).with_container(root));
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    project(&mut e, &s, child, CanvasPoint::new(50., 70.));
    assert_eq!(
        e.view().first_locked_coordinate_write(
            &s,
            &[GraphChange::MoveNodes(vec![(root, CanvasPoint::default())])]
        ),
        Some(child)
    );
    project(&mut e, &s, root, CanvasPoint::default());
    assert_eq!(
        e.view().first_locked_coordinate_write(
            &s,
            &[GraphChange::ResizeNode {
                node: root,
                sizing: s.node(root).unwrap().sizing
            }]
        ),
        Some(root)
    );
}
fn bent() -> (CanvasEngine, GraphStore, EdgeId) {
    let (mut g, a, b) = pair();
    let edge = g.add_edge(
        Edge::between_nodes(a, b)
            .with_waypoints(vec![CanvasPoint::new(350., 300.)])
            .with_label("edge"),
    );
    let s = GraphStore::new(g);
    let mut p = CanvasProfile::default();
    p.frame_budget.max_dirty_routes_per_frame = Some(0);
    p.interaction.marquee_select_edges = true;
    let mut e = CanvasEngine::new(p);
    frame(&mut e, &s);
    (e, s, edge)
}
#[test]
fn zero_budget_stays_idle_and_input_preserves_preview() {
    let (mut e, mut s, id) = bent();
    let wake = e.wake_demand();
    assert!(wake.motion.deferred_routes);
    assert!(!wake.needs_visual_frame());
    assert!(!wake.redraw);
    let _ = e.tick(&s, 0.016);
    assert!(!e.tick(&s, 0.016).redraw);
    e.set_occluders(&[ViewRect::new(
        ViewPoint::new(1., 1.),
        ViewSize::new(20., 20.),
    )]);
    send(&mut e, &mut s, CanvasInput::PointerMove(sample(350., 130.)));
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(350., 130.)));
    assert!(e.view().edge_route(id).is_none());
    let f = frame(&mut e, &s);
    assert_eq!(f.stats.dirty_edges_resolved, 0);
    assert_eq!(
        f.hit_plan.pick(e.view(), &s, ViewPoint::new(350., 130.)),
        HitTarget::Edge(id)
    );
    e.set_frame_budget_policy(FrameBudgetPolicy::default());
    assert!(e.wake_demand().redraw);
    frame(&mut e, &s);
    assert!(e.view().edge_route(id).is_some());
}
#[test]
fn labels_project_on_published_preview() {
    let (mut e, mut s, id) = bent();
    let mut f = frame(&mut e, &s);
    let mut h = e.take_frame_hits_scratch();
    h.clear();
    h.push_label(
        id,
        0,
        Some(ViewRect::new(
            ViewPoint::new(330., 120.),
            ViewSize::new(40., 20.),
        )),
    );
    assert_eq!(
        e.publish_frame_hits_reusing(&mut f, &mut h),
        PublishHitsOutcome::Published
    );
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(350., 130.)));
    send(&mut e, &mut s, CanvasInput::PointerMove(sample(400., 130.)));
    send(&mut e, &mut s, CanvasInput::PointerUp(sample(400., 130.)));
    let EdgeLabelPlacement::AlongPath {
        progress,
        normal_offset,
        ..
    } = s.edge(id).unwrap().label_placement
    else {
        panic!()
    };
    assert_eq!(normal_offset, 0.);
    assert!((progress - 2. / 3.).abs() < 0.01);
}
#[test]
fn occluded_up_does_not_confirm_pending_click() {
    let (g, a, b) = pair();
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let mut selection = Selection::default();
    selection.nodes.extend([a, b]);
    e.set_selection(&s, selection);
    frame(&mut e, &s);
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(140., 120.)));
    e.set_occluders(&[ViewRect::new(
        ViewPoint::new(130., 110.),
        ViewSize::new(30., 30.),
    )]);
    let fx = send(&mut e, &mut s, CanvasInput::PointerUp(sample(140., 120.)));
    assert!(
        !fx.events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::NodeClicked { .. }))
    );
    assert_eq!(e.view().selection().nodes.len(), 2);
}
#[test]
fn hiding_primary_releases_capture() {
    let (g, a, _) = pair();
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(140., 120.)));
    send(&mut e, &mut s, CanvasInput::PointerMove(sample(230., 120.)));
    assert!(e.has_active_gesture());
    e.set_view_node_hidden(&s, a, true);
    assert!(!e.has_active_gesture());
    assert_eq!(
        e.take_pending_effects().capture,
        PointerCaptureEffect::Release
    );
}
#[test]
fn selection_and_knife_follow_only_the_painted_shaft() {
    for (y, hit) in [(130., true), (300., false)] {
        for cut in [false, true] {
            let (mut e, mut s, id) = bent();
            if cut {
                e.set_tool_mode(ToolMode::Cut);
            }
            let start = sample(332., y - 32.);
            let end = sample(368., y + 32.);
            send(&mut e, &mut s, CanvasInput::PointerDown(start));
            send(&mut e, &mut s, CanvasInput::PointerMove(end));
            send(&mut e, &mut s, CanvasInput::PointerUp(end));
            if cut {
                assert_eq!(s.edge(id).is_none(), hit, "knife at {y}");
            } else {
                assert_eq!(
                    e.view().selection().edges.contains(&id),
                    hit,
                    "marquee at {y}"
                );
            }
        }
    }
}
#[test]
fn peek_keeps_new_projection() {
    let (g, a, b) = pair();
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    frame(&mut e, &s);
    e.begin_peek_reveal(&s, RevealTarget::Node(a), Default::default(), None)
        .unwrap();
    let pos = CanvasPoint::new(240., 140.);
    project(&mut e, &s, b, pos);
    e.end_peek_reveal(&s, None).unwrap();
    assert_eq!(e.view().view_resting_pos(b), Some(pos));
    assert!(e.view().is_node_projected(b));
}
#[test]
fn strict_input_to_body_reverses_the_persisted_edge() {
    let (mut g, a, b) = pair();
    let input = g.add_port(Port::new(a, "in", PortDirection::In));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    e.begin_connect_from_port(&s, input);
    assert!(e.is_connecting());
    send(&mut e, &mut s, CanvasInput::PointerMove(sample(550., 130.)));
    assert!(
        matches!(e.presentation(&s).connection_preview.unwrap().target,Some((_,ConnectionDecision::Allowed{source,target,..})) if source.node==b && target.node==a)
    );
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(550., 130.)));
    let mut found = Vec::new();
    s.for_each_edge(&mut |edge| found.push((edge.source, edge.target, edge.target_anchor)));
    assert_eq!(found, [(b, a, EdgeAnchor::Port(input))]);
}
#[test]
fn click_far_from_previous_port_does_not_replace_its_wire() {
    let (mut g, a, b) = pair();
    let third = g.add_node(card(300., 300.));
    let input = g.add_port(Port::new(b, "in", PortDirection::In));
    let mut original = Edge::between_nodes(third, b);
    original.target_anchor = EdgeAnchor::Port(input);
    let old = g.add_edge(original);
    let mut s = GraphStore::new(g);
    let mut policy = s.policy();
    policy.replace_on_single_capacity = true;
    s.set_policy(policy);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    e.begin_connect_from_node(&s, a, None);
    send(&mut e, &mut s, CanvasInput::PointerMove(sample(500., 130.)));
    let preview = e.presentation(&s).connection_preview.unwrap();
    let (target, decision) = preview.target.unwrap();
    assert_eq!(target.anchor, EdgeAnchor::Port(input));
    assert!(decision.is_allowed());
    send(&mut e, &mut s, CanvasInput::PointerMove(sample(501., 130.)));
    assert_eq!(
        e.presentation(&s).connection_preview.unwrap().target,
        Some((target, decision))
    );
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(573., 130.)));
    assert!(s.edge(old).is_some());
    let mut body = false;
    s.for_each_edge(&mut |edge| {
        body |= edge.source == a && edge.target == b && edge.target_anchor.port_id().is_none()
    });
    assert!(body);
}
#[test]
fn fixed_card_stays_connected_during_unrelated_sync() {
    let mut g: Graph = Graph::new();
    let mut fixed = card(100., 100.);
    fixed.draggable = Some(false);
    fixed.resizable = Some(false);
    let a = g.add_node(fixed);
    let b = g.add_node(card(500., 100.));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    e.begin_connect_from_node(&s, a, None);
    assert!(e.is_connecting());
    let receipt = applied(
        s.apply_remote_changes(&[GraphChange::MoveNodes(vec![(
            b,
            CanvasPoint::new(540., 100.),
        )])])
        .unwrap(),
    );
    e.sync_remote_receipt(&s, &receipt);
    assert!(e.is_connecting());
}
#[test]
fn invalid_pinch_does_not_advance_detent_or_change_size() {
    let (g, _, _) = pair();
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    e.set_zoom_detent(Some(ZoomDetent::hundred_percent()));
    let pinch = |p, size| CanvasInput::Pinch(PinchSample::new(p, 0.06_f32.exp(), size));
    send(
        &mut e,
        &mut s,
        pinch(ViewPoint::new(f32::NAN, 0.), ViewSize::new(40., 40.)),
    );
    assert_eq!(e.viewport_size(), SIZE);
    send(&mut e, &mut s, pinch(ViewPoint::default(), SIZE));
    assert_eq!(e.viewport().zoom, 1.);
}
#[test]
fn held_pan_suppresses_early_settlement() {
    let (g, _, _) = pair();
    let mut s = GraphStore::new(g);
    let mut p = CanvasProfile::default();
    p.camera.constraints = ViewportConstraints::with_world_extent(CanvasRect::new(
        CanvasPoint::default(),
        CanvasSize::new(1200., 1000.),
    ));
    p.motion = p.motion.with_overscroll_resistance(0.65);
    let mut e = CanvasEngine::new(p);
    frame(&mut e, &s);
    e.set_tool_mode(ToolMode::Hand);
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(300., 300.)));
    send(&mut e, &mut s, CanvasInput::PointerMove(sample(380., 300.)));
    assert!(e.viewport().pan.x > 0.);
    let settled = |fx: CanvasEffects| {
        fx.events
            .into_iter()
            .filter(|ev| matches!(ev, CanvasEvent::ViewportSettled(_)))
            .count()
    };
    assert_eq!(settled(e.settle_animations()), 0);
    let count = settled(send(
        &mut e,
        &mut s,
        CanvasInput::PointerUp(sample(380., 300.)),
    )) + settled(e.settle_animations());
    assert_eq!(count, 1);
}

#[test]
fn document_and_restored_folds_are_reported_once() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(container(0., 0.));
    let child = g.add_node(card(60., 80.).with_container(root));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    applied(e.command(
        &mut s,
        vec![GraphChange::SetContainerCollapsed {
            node: root,
            collapsed: true,
        }],
    ));
    let fold = CanvasEvent::ContainerFoldChanged {
        node: root,
        collapsed: true,
    };
    assert_eq!(
        e.take_pending_effects()
            .events
            .iter()
            .filter(|x| **x == fold)
            .count(),
        1
    );
    let receipt = applied(
        s.apply_remote_changes(&[GraphChange::SetContainerCollapsed {
            node: root,
            collapsed: false,
        }])
        .unwrap(),
    );
    let fx = e.sync_remote_receipt(&s, &receipt);
    assert_eq!(
        fx.events
            .iter()
            .filter(|x| matches!(
                x,
                CanvasEvent::ContainerFoldChanged {
                    collapsed: false,
                    ..
                }
            ))
            .count(),
        1
    );
    let mut state = e.save_view_state();
    state.fold_overrides.insert(child, true);
    let fx = e.restore_view_state(&s, state.clone());
    assert_eq!(
        fx.events
            .iter()
            .filter(|x| matches!(
                x,
                CanvasEvent::NodeFoldToggled {
                    collapsed: true,
                    ..
                }
            ))
            .count(),
        1
    );
    assert!(
        !e.restore_view_state(&s, state)
            .events
            .iter()
            .any(|x| matches!(x, CanvasEvent::NodeFoldToggled { .. }))
    );
    e.set_focus_root(&s, Some(child));
    e.take_pending_effects();
    applied(e.apply_batch(
        &mut s,
        ChangeBatch::new(vec![GraphChange::Delete {
            nodes: vec![child],
            edges: vec![],
        }]),
    ));
    assert_eq!(
        e.take_pending_effects()
            .events
            .iter()
            .filter(|x| matches!(x, CanvasEvent::FocusRootChanged { root: None, .. }))
            .count(),
        1
    );
}
#[test]
fn remote_move_cancels_only_changed_animation_targets() {
    for gap in [false, true] {
        let (g, a, b) = pair();
        let mut s = GraphStore::new(g);
        let mut e = CanvasEngine::default();
        frame(&mut e, &s);
        let before = e.capture_layout_snapshot(&s);
        applied(e.command(
            &mut s,
            vec![GraphChange::MoveNodes(vec![
                (a, CanvasPoint::new(110., 160.)),
                (b, CanvasPoint::new(510., 160.)),
            ])],
        ));
        assert!(e.animate_layout_from(&before, &s));
        let dest = CanvasPoint::new(210., 210.);
        let mut r = applied(
            s.apply_remote_changes(&[GraphChange::MoveNodes(vec![(a, dest)])])
                .unwrap(),
        );
        if gap {
            r = applied(
                s.apply_remote_changes(&[GraphChange::SetNodesMuted {
                    nodes: vec![b],
                    muted: true,
                }])
                .unwrap(),
            );
        }
        e.sync_remote_receipt(&s, &r);
        assert_eq!(e.presented_pos(a), Some(dest));
        assert_ne!(e.presented_pos(b), e.view().view_resting_pos(b));
    }
}
#[test]
fn disabling_animated_chrome_requests_repaint() {
    let (g, _, _) = pair();
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    send(&mut e, &mut s, CanvasInput::PointerMove(sample(140., 120.)));
    assert!(e.wake_demand().motion.optical_animation);
    let mut motion = e.profile().motion;
    motion.optical.max_active_channels = 0;
    let fx = e.set_motion_profile_with_effects(motion);
    assert!(fx.redraw);
    assert!(!e.wake_demand().motion.optical_animation);
}
#[test]
fn hull_padding_counts_as_on_screen_and_can_be_picked() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(container(500., 500.));
    g.add_node(card(105., 50.).with_container(root));
    let mut e = CanvasEngine::default();
    e.sync(&g);
    e.set_container_hull(root, Some(HullOptions::new(24., 4.)));
    let area = ViewRect::new(ViewPoint::default(), ViewSize::new(100., 100.));
    assert!(e.view().has_visible_nodes(area));
    assert!(!e.view().is_content_offscreen(area));
    assert_eq!(e.view().pick_node(&g, ViewPoint::new(95., 80.)), Some(root));
}
#[test]
fn deep_projected_frames_fit_bottom_up() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(container(0., 0.));
    let mut owner = root;
    for _ in 0..64 {
        owner = g.add_node(container(0., 0.).with_container(owner));
    }
    g.add_node(card(100., 100.).with_container(owner));
    let mut v = CanvasView::new();
    assert!(v.auto_fit_projected_containers(&g, 2.));
    let bounds = v.node_rect(&g, root).unwrap();
    assert_eq!(bounds.left(), -30.);
    assert_eq!(bounds.size.width, 360.);
}
struct Counted {
    graph: Graph,
    ports: std::cell::Cell<usize>,
    edges: std::cell::Cell<usize>,
}
impl GraphSource for Counted {
    fn revisions(&self) -> Option<GraphRevisions> {
        None
    }
    fn source_id(&self) -> GraphId {
        self.graph.id
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        GraphSource::node(&self.graph, id)
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        GraphSource::edge(&self.graph, id)
    }
    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        GraphSource::port(&self.graph, id)
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.graph.for_each_node(f)
    }
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.graph.for_each_edge(f)
    }
    fn for_each_port(&self, f: &mut dyn FnMut(PortFacts<'_>)) {
        self.ports.set(self.ports.get() + 1);
        self.graph.for_each_port(f);
    }
    fn try_for_each_edge(
        &self,
        f: &mut dyn FnMut(EdgeFacts<'_>) -> std::ops::ControlFlow<()>,
    ) -> std::ops::ControlFlow<()> {
        self.graph.try_for_each_edge(&mut |edge| {
            self.edges.set(self.edges.get() + 1);
            f(edge)
        })
    }
}
#[test]
fn one_flat_port_scan_and_minimap_short_circuit() {
    let (mut graph, a, b) = pair();
    let port = graph.add_port(Port::new(a, "out", PortDirection::Out));
    for _ in 0..20 {
        graph.add_node(card(100., 100.));
        graph.add_edge(Edge::between_nodes(a, b));
    }
    let s = Counted {
        graph,
        ports: Default::default(),
        edges: Default::default(),
    };
    let mut v = CanvasView::new();
    v.sync_graph(&s);
    s.ports.set(0);
    assert_eq!(
        v.nearest_port(&s, ViewPoint::new(200., 130.), 12., |_| true),
        Some(port)
    );
    assert_eq!(s.ports.get(), 1);
    let proj = MiniMapProjection::build(
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(800., 600.)),
        ViewRect::new(ViewPoint::default(), ViewSize::new(200., 160.)),
        4.,
    )
    .unwrap();
    let mut options = MiniMapOptions::with_edges(true);
    options.max_edges = Some(2);
    s.edges.set(0);
    let _ = build_minimap_scene(&s, &v, &Default::default(), SIZE, proj, options);
    assert_eq!(s.edges.get(), 2);
}

#[test]
fn canonical_axes_survive_width_constraint_change() {
    let mut g: Graph = Graph::new();
    let id = g.add_node(Node::new("card", CanvasPoint::default(), ()).with_fixed_width(120.));
    let mut v = CanvasView::new();
    v.sync_graph(&g);
    v.set_node_geometry(
        &g,
        id,
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(120., 72.)),
        None,
        MeasurementKind::Canonical,
    );
    g.nodes.get_mut(&id).unwrap().sizing = NodeSizing::default();
    v.sync_graph(&g);
    assert_eq!(v.canonical_axis_measured_size(id), Some((None, Some(72.))));
}

#[test]
fn overlay_publication_keeps_only_painted_authored_edges() {
    let (mut g, a, b) = pair();
    let shown = g.add_edge(Edge::between_nodes(a, b));
    let mut hidden = Edge::between_nodes(b, a);
    hidden.hidden = true;
    let absent = g.add_edge(hidden);
    let mut e = CanvasEngine::default();
    let mut f = frame(&mut e, &g);
    let mut h = e.take_frame_hits_scratch();
    h.clear();
    for i in 0..100 {
        h.push_edge_overlay(
            OverlayId::new(i),
            ViewRect::new(ViewPoint::new(50. + i as f32, 60.), ViewSize::new(1., 1.)),
            if i % 2 == 0 { shown } else { absent },
        );
    }
    assert_eq!(
        e.publish_frame_hits_reusing(&mut f, &mut h),
        PublishHitsOutcome::Published
    );
    assert_eq!(f.hit_plan.overlay_debug_rects().count(), 50);
}

#[test]
fn finite_budget_is_reserved_for_formal_frames() {
    let (mut graph, a, b) = pair();
    let edges: Vec<_> = (0..5)
        .map(|_| {
            graph.add_edge(
                Edge::between_nodes(a, b).with_waypoints(vec![CanvasPoint::new(350., 300.)]),
            )
        })
        .collect();
    let mut s = GraphStore::new(graph);
    let mut e = CanvasEngine::default();
    e.set_frame_budget_policy(FrameBudgetPolicy {
        max_dirty_routes_per_frame: Some(1),
        ..Default::default()
    });
    for solved in 1..=5 {
        let f = frame(&mut e, &s);
        assert_eq!(f.stats.dirty_edges_resolved, 1);
        assert_eq!(e.wake_demand().motion.route_progress, solved < 5);
        e.set_occluders(&[ViewRect::new(
            ViewPoint::new(solved as f32, 2.),
            ViewSize::new(10., 10.),
        )]);
        send(&mut e, &mut s, CanvasInput::PointerMove(sample(350., 130.)));
        assert_eq!(
            edges
                .iter()
                .filter(|&&id| e.view().edge_route(id).is_some())
                .count(),
            solved
        );
    }
}

#[test]
fn moving_members_replace_resting_hull_coverage() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(container(500., 500.));
    let child = g.add_node(card(200., 50.).with_container(root));
    let mut view = CanvasView::new();
    view.sync_graph(&g);
    view.set_container_hull(root, Some(HullOptions::new(24., 4.)));
    let area = ViewRect::new(ViewPoint::default(), ViewSize::new(100., 100.));
    assert!(view.is_content_offscreen(area));
    let mut live = InteractionPresentation::default();
    live.dragging_nodes.insert(child);
    live.drag_delta = CanvasPoint::new(-95., 0.);
    assert!(view.has_live_visible_nodes(area, view.viewport(), &live));
    live.drag_delta = CanvasPoint::new(100., 0.);
    assert!(!view.has_live_visible_nodes(area, view.viewport(), &live));
}

#[test]
fn folding_parent_cancels_drag_but_collapsed_container_carries_children() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(container(50., 50.));
    let child = g.add_node(card(100., 100.).with_container(root));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(150., 130.)));
    send(&mut e, &mut s, CanvasInput::PointerMove(sample(210., 150.)));
    assert!(e.has_active_gesture());
    e.set_view_container_collapsed_with_animation(&s, root, Some(true), false);
    assert_eq!(
        e.take_pending_effects().capture,
        PointerCaptureEffect::Release
    );
    assert!(!e.has_active_gesture());
    assert!(!e.view().is_node_effectively_visible(child));
    frame(&mut e, &s);
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(150., 65.)));
    send(&mut e, &mut s, CanvasInput::PointerMove(sample(200., 95.)));
    send(&mut e, &mut s, CanvasInput::PointerUp(sample(200., 95.)));
    let delta = s.node(root).unwrap().pos - CanvasPoint::new(50., 50.);
    assert_ne!(delta, CanvasPoint::default());
    assert_eq!(
        s.node(child).unwrap().pos,
        CanvasPoint::new(100., 100.) + delta
    );
}
