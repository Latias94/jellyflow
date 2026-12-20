use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(800., 600.);
const MIN_HIT: ViewSize = ViewSize::new(28., 28.);
const CARD: ViewPoint = ViewPoint::new(350., 380.);
const WIRE: ViewPoint = ViewPoint::new(360., 154.);
const LABELS: [ViewPoint; 2] = [ViewPoint::new(300., 150.), ViewPoint::new(420., 215.)];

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

fn badge(center: ViewPoint) -> ViewRect {
    ViewRect::new(
        ViewPoint::new(center.x - 5., center.y - 5.),
        ViewSize::new(10., 10.),
    )
}

fn scene(mode: EdgeDropMode) -> (CanvasEngine, GraphStore, NodeId, EdgeId) {
    let mut graph = Graph::new();
    let mut node = |x, y| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, y), ())
                .with_fixed_size(CanvasSize::new(100., 60.)),
        )
    };
    let card = node(300., 350.);
    let a = node(80., 120.);
    let b = node(560., 120.);
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::Straight)
            .with_label("causes?")
            .with_extra_label(EdgeLabel::new("source")),
    );
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.drop.edge_drop_mode = mode;
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, SIZE);
    let mut frame = engine.finish_frame(&store, mount, []);
    let mut hits = FrameHits::default();
    for (slot, center) in LABELS.into_iter().enumerate() {
        hits.push_label_with_min_hit(edge, slot, Some(badge(center)), MIN_HIT);
    }
    hits.push_adornment_with_min_hit(card, 3, badge(ViewPoint::new(410., 345.)), MIN_HIT);
    hits.push_host_part_with_min_hit(
        HostPartId(5),
        badge(ViewPoint::new(500., 440.)),
        CanvasPaintLayer::AboveForeground,
        MIN_HIT,
    );
    assert!(engine.publish_frame_hits(&mut frame, hits));
    (engine, store, card, edge)
}

#[test]
fn minimum_hit_areas_preserve_center_and_ignore_invalid_axes() {
    let rect = badge(LABELS[0]);
    let expanded = rect.expand_to_min_size(MIN_HIT);
    assert_eq!(expanded.center(), rect.center());
    assert_eq!(expanded.size, MIN_HIT);
    for small in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -5., 0., 8.] {
        let wide = rect.expand_to_min_size(ViewSize::new(32., small));
        assert_eq!(wide.size, ViewSize::new(32., 10.));
        assert_eq!(wide.center(), rect.center());
        assert_eq!(wide.expand_to_min_size(ViewSize::new(small, 8.)), wide);
    }
    let extreme = ViewRect::new(ViewPoint::new(f32::MAX, 0.), rect.size);
    assert!(
        extreme
            .expand_to_min_size(ViewSize::new(f32::MAX, 20.))
            .is_positive_finite()
    );
    assert_eq!(
        ViewRect::default().expand_to_min_size(MIN_HIT),
        ViewRect::default()
    );
}

#[test]
fn hit_details_report_expanded_bounds_for_each_native_part() {
    let (engine, store, card, edge) = scene(EdgeDropMode::Disabled);
    let plan = engine.hit_plan().unwrap();
    for (center, part) in [
        (LABELS[1], CanvasPart::EdgeLabel { edge, slot: 1 }),
        (
            ViewPoint::new(410., 345.),
            CanvasPart::NodeAdornment {
                node: card,
                slot: 3,
            },
        ),
        (ViewPoint::new(500., 440.), CanvasPart::Host(HostPartId(5))),
    ] {
        let point = ViewPoint::new(center.x + 13., center.y - 13.);
        assert!(!badge(center).contains_point(point));
        let hit = plan.pick_detail(engine.view(), &store, point);
        assert_eq!(hit.part, part);
        assert_eq!(hit.bounds, Some(badge(center).expand_to_min_size(MIN_HIT)));
        let outside = ViewPoint::new(center.x + 15., center.y);
        assert_ne!(plan.pick_detail(engine.view(), &store, outside).part, part);
    }
}

#[test]
fn edge_policy_defaults_and_legacy_splice_round_trip() {
    let mut policy: DropPolicy = serde_json::from_str(r#"{"enable_edge_splice":true}"#).unwrap();
    assert_eq!(policy.edge_drop_mode, EdgeDropMode::Disabled);
    assert_eq!(policy.effective_edge_drop_mode(), EdgeDropMode::Splice);
    assert!(policy.external_allow_edge_attach);
    policy.edge_drop_mode = EdgeDropMode::Attach;
    assert_eq!(policy.effective_edge_drop_mode(), EdgeDropMode::Attach);
    policy.external_allow_edge_attach = false;
    assert_eq!(
        serde_json::from_value::<DropPolicy>(serde_json::to_value(policy).unwrap()).unwrap(),
        policy
    );
}

#[test]
fn cards_and_excerpts_attach_to_measured_slots_or_wires_without_default_edits() {
    for mode in [
        EdgeDropMode::Attach,
        EdgeDropMode::AttachOnLabelSpliceOnWire,
    ] {
        for external in [false, true] {
            for (point, slot) in [
                (LABELS[0], Some(0)),
                (ViewPoint::new(432., 215.), Some(1)),
                (WIRE, None),
            ] {
                let (mut engine, mut store, card, edge) = scene(mode);
                let ctx = InputContext::default();
                let before = store.revisions();
                let start = if external {
                    CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                        payload_id: "excerpt".into(),
                        sample: pointer(CARD, 1.),
                    })
                } else {
                    CanvasInput::PointerDown(pointer(CARD, 1.))
                };
                engine.dispatch(&mut store, start, ctx);
                let hover = if external {
                    CanvasInput::ExternalDrag(ExternalDragInput::Move(pointer(point, 1.1)))
                } else {
                    CanvasInput::PointerMove(pointer(point, 1.1))
                };
                engine.dispatch(&mut store, hover, ctx);
                let state = engine.presentation(&store);
                let preview = state.drop_preview.unwrap();
                let position = point.to_canvas_point(engine.viewport()).unwrap();
                let splice = mode == EdgeDropMode::AttachOnLabelSpliceOnWire && slot.is_none();
                assert_eq!(preview.target_edge, Some(edge));
                assert_eq!(
                    state.is_edge_splice_target(ViewEdgeId::Authored(edge)),
                    splice
                );
                assert_eq!(
                    state.is_edge_attach_target(ViewEdgeId::Authored(edge)),
                    !splice
                );
                assert!(!state.is_edge_attach_target(ViewEdgeId::Structural(card)));
                assert_eq!(
                    state.edge_attach_target(),
                    (!splice).then_some((edge, slot))
                );
                assert_eq!(
                    preview.intent.canvas_position(CanvasPoint::default()),
                    position
                );
                if !splice {
                    assert_eq!(
                        preview.intent,
                        DropIntent::AttachToEdge {
                            edge,
                            label_slot: slot,
                            position
                        }
                    );
                }
                let release = if external {
                    CanvasInput::ExternalDrag(ExternalDragInput::Drop(pointer(point, 1.2)))
                } else {
                    CanvasInput::PointerUp(pointer(point, 1.2))
                };
                let mut calls = 0;
                let effects =
                    engine.dispatch_with_drop_handler(&mut store, release, ctx, |_, request| {
                        calls += 1;
                        assert_eq!(request.preview, preview);
                        assert_eq!(
                            request.default_batch.expected_geometry_rev,
                            Some(before.geometry)
                        );
                        assert_eq!(
                            request.external_payload_id.as_deref(),
                            external.then_some("excerpt")
                        );
                        if !external {
                            assert_eq!(request.drag_roots, [card]);
                        }
                        if splice {
                            return DropCommitOutcome::Noop;
                        }
                        assert!(request.default_batch.is_empty());
                        DropCommitOutcome::Unhandled
                    });
                assert_eq!(calls, 1);
                assert_eq!(effects.drop_handled, !external || splice);
                assert!(
                    !effects
                        .events
                        .iter()
                        .any(|e| matches!(e, CanvasEvent::DropCommitted { .. }))
                );
                assert_eq!(store.revisions(), before);
                assert_eq!(store.graph().nodes[&card].pos, CanvasPoint::new(300., 350.));
                assert_eq!(store.graph().edges.len(), 1);
                assert!(store.edge(edge).is_some() && !store.can_undo());
                assert!(!engine.needs_tick());
            }
        }
    }
}

#[test]
fn attachment_commit_requires_host_semantic_completion_and_uses_release_slot() {
    for completed in [false, true] {
        let (mut engine, mut store, _, edge) = scene(EdgeDropMode::Attach);
        let ctx = InputContext::default();
        let enter = ExternalDragInput::Enter {
            payload_id: "citation".into(),
            sample: pointer(LABELS[0], 1.),
        };
        engine.dispatch(&mut store, CanvasInput::ExternalDrag(enter), ctx);
        assert_eq!(
            engine.presentation(&store).edge_attach_target(),
            Some((edge, Some(0)))
        );
        let input = CanvasInput::ExternalDrag(ExternalDragInput::Drop(pointer(LABELS[1], 1.1)));
        let effects =
            engine.dispatch_with_drop_handler(&mut store, input, ctx, |target, request| {
                assert!(matches!(
                    request.preview.intent,
                    DropIntent::AttachToEdge {
                        label_slot: Some(1),
                        ..
                    }
                ));
                let mut batch = request.default_batch;
                batch.changes.push(GraphChange::SetEdgeLabelPlacement {
                    edge,
                    placement: EdgeLabelPlacement::along_path(0.35),
                });
                DropCommitOutcome::from_apply(target.apply_change_batch(&batch), completed)
            });
        assert!(effects.drop_handled && store.can_undo());
        assert_eq!(
            effects
                .events
                .iter()
                .filter(|e| matches!(e, CanvasEvent::DropCommitted { .. }))
                .count(),
            usize::from(completed)
        );
    }
}

#[test]
fn measured_label_and_wire_take_priority_in_a_sibling_gap() {
    let mut graph: Graph = Graph::new();
    let mut card = |y, order| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(200., y), ())
                .with_sibling_order(order)
                .with_fixed_size(CanvasSize::new(120., 60.)),
        )
    };
    let a = card(100., 0);
    let b = card(240., 1);
    let edge = graph.add_edge(
        Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Bottom),
            b,
            EdgeAnchor::side(HandlePosition::Top),
            (),
        )
        .with_route(EdgeRoute::Straight)
        .with_label("relation"),
    );
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let point = CanvasPoint::new(260., 200.);
    let probe = |engine: &CanvasEngine, mode| {
        let mut policy = DropPolicy::default();
        policy.edge_drop_mode = mode;
        evaluate_drop_zone(
            &store,
            engine.view(),
            point,
            DragSubject::External("quote"),
            &Default::default(),
            &Default::default(),
            policy,
            ModifiersState::default(),
            1.,
        )
        .intent
    };
    assert!(matches!(
        probe(&engine, EdgeDropMode::Disabled),
        DropIntent::InsertSibling { .. }
    ));
    assert!(matches!(
        probe(&engine, EdgeDropMode::Attach),
        DropIntent::AttachToEdge {
            label_slot: None,
            ..
        }
    ));
    let mode = EdgeDropMode::AttachOnLabelSpliceOnWire;
    assert!(matches!(
        probe(&engine, mode),
        DropIntent::SpliceEdge { .. }
    ));
    engine.register_edge_label_bounds(edge, badge(ViewPoint::new(260., 200.)));
    assert!(matches!(
        probe(&engine, mode),
        DropIntent::AttachToEdge {
            label_slot: Some(0),
            ..
        }
    ));
}

#[test]
fn drop_probes_reject_incident_edges_disabled_excerpts_and_stale_measurements() {
    let (mut engine, store, card, edge) = scene(EdgeDropMode::Attach);
    let probe = |engine: &CanvasEngine, point: ViewPoint, subject, policy| {
        evaluate_drop_zone(
            &store,
            engine.view(),
            point.to_canvas_point(engine.viewport()).unwrap(),
            subject,
            &Default::default(),
            &Default::default(),
            policy,
            ModifiersState::default(),
            engine.viewport().zoom,
        )
        .target_edge
    };
    let mut rules = engine.profile().drop;
    rules.external_allow_edge_attach = false;
    for point in [LABELS[1], WIRE] {
        assert_eq!(
            probe(&engine, point, DragSubject::External("quote"), rules),
            None
        );
        assert_eq!(
            probe(
                &engine,
                point,
                DragSubject::Node(store.edge(edge).unwrap().source),
                rules
            ),
            None
        );
        assert_eq!(
            probe(&engine, point, DragSubject::Node(card), rules),
            Some(edge)
        );
    }
    engine.suppress_edge_label_hit_at(edge, 1);
    assert_eq!(
        probe(&engine, LABELS[1], DragSubject::Node(card), rules),
        None
    );
    engine.register_edge_label_bounds_at(edge, 1, badge(LABELS[1]));
    assert_eq!(
        probe(&engine, LABELS[1], DragSubject::Node(card), rules),
        Some(edge)
    );
    engine.set_viewport(ViewportTransform::new(CanvasPoint::new(-50., 80.), 1.5).unwrap());
    assert_eq!(
        probe(&engine, LABELS[1], DragSubject::Node(card), rules),
        None
    );
}
