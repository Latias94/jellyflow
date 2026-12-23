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
fn edge_policy_defaults_and_round_trip() {
    let mut policy: DropPolicy = serde_json::from_str(r#"{"enable_edge_splice":true}"#).unwrap();
    assert_eq!(policy.edge_drop_mode, EdgeDropMode::Splice);
    assert!(policy.external_allow_edge_attach);
    policy.edge_drop_mode = EdgeDropMode::Attach;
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
                            position,
                            progress: (position.x - 180.0) / 380.0,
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
                    engine.dispatch_with_drop_handler(&mut store, release, ctx, |_, _, request| {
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
            engine.dispatch_with_drop_handler(&mut store, input, ctx, |target, _, request| {
                assert!(matches!(
                    request.preview.intent,
                    DropIntent::AttachToEdge {
                        label_slot: Some(1),
                        ..
                    }
                ));
                assert_eq!(
                    request.default_batch.expected_content_rev,
                    Some(target.revisions().content)
                );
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

#[test]
fn dynamic_occluder_blocks_captured_and_external_drop_reprobes() {
    for external in [true, false] {
        let (mut engine, mut store, _, _) = scene(EdgeDropMode::Attach);
        let blocked = InputContext::default().with_over_occluder(true);
        let start = if external {
            CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                payload_id: "x".into(),
                sample: pointer(CARD, 1.),
            })
        } else {
            CanvasInput::PointerDown(pointer(CARD, 1.))
        };
        engine.dispatch(&mut store, start, Default::default());
        let movement = |time| {
            if external {
                CanvasInput::ExternalDrag(ExternalDragInput::Move(pointer(LABELS[1], time)))
            } else {
                CanvasInput::PointerMove(pointer(LABELS[1], time))
            }
        };
        engine.dispatch(&mut store, movement(1.1), Default::default());
        assert!(engine.presentation(&store).edge_attach_target().is_some());
        engine.dispatch(&mut store, movement(1.2), blocked);
        for event in [
            CanvasInput::Tick { dt_secs: 0.05 },
            CanvasInput::ModifiersChanged(ModifiersState::new(true, false, false, false, false)),
        ] {
            engine.dispatch(&mut store, event, Default::default());
            assert!(engine.presentation(&store).edge_attach_target().is_none());
        }
        let release = if external {
            CanvasInput::ExternalDrag(ExternalDragInput::Drop(pointer(LABELS[1], 1.3)))
        } else {
            CanvasInput::PointerUp(pointer(LABELS[1], 1.3))
        };
        engine.dispatch_with_drop_handler(&mut store, release, blocked, |_, _, _| {
            panic!("occluded drop")
        });
    }
}

#[test]
fn explicit_registration_and_host_foreground_validate_relation_slots() {
    let (mut engine, mut store, _, edge) = scene(EdgeDropMode::AttachOnLabelSpliceOnWire);
    engine.register_edge_label_bounds_at(edge, 999, badge(WIRE));
    assert_eq!(engine.edge_label_bounds_at(edge, 999), None);
    let mount = engine.begin_frame(&store, SIZE);
    let mut frame = engine.finish_frame(&store, mount, []);
    frame
        .hit_plan
        .register_edge_label_bounds_at(edge, 999, badge(WIRE));
    assert_eq!(frame.hit_plan.edge_label_bounds_at(edge, 999), None);
    let mut hits = FrameHits::default();
    hits.push_label(edge, 0, Some(badge(WIRE)));
    hits.push_host_part(
        HostPartId(42),
        badge(WIRE),
        CanvasPaintLayer::AboveForeground,
    );
    assert!(engine.publish_frame_hits(&mut frame, hits));
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "x".into(),
            sample: pointer(WIRE, 1.),
        }),
        Default::default(),
    );
    let state = engine.presentation(&store);
    assert!(state.edge_attach_target().is_none());
    assert!(!state.is_edge_splice_target(ViewEdgeId::Authored(edge)));
}

#[test]
fn preview_reflow_preserves_attachment_and_publication_reprobes_stationary_drag() {
    let (mut engine, mut store, card, edge) = scene(EdgeDropMode::AttachOnLabelSpliceOnWire);
    let enter = || {
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "x".into(),
            sample: pointer(LABELS[0], 1.),
        })
    };
    engine.dispatch_with_handlers(
        &mut store,
        enter(),
        Default::default(),
        |_, _, _, _| Some([(card, CanvasPoint::new(270., 410.))].into_iter().collect()),
        |_, _, _| unreachable!(),
    );
    let state = engine.presentation(&store);
    let mut view = engine.view().clone();
    let plan = view.build_edge_paint_plan(&store, SIZE, &state);
    let mut item = plan.resting_edges[0];
    item.selected = true;
    let role = resolve_edge_visual_state(&item, &state);
    assert!(role.highlights_label(0) && !role.highlights_label(1));
    let mut cut = state.clone();
    cut.cut_edges.insert(edge);
    assert_eq!(
        resolve_edge_visual_state(&item, &cut),
        EdgeVisualRole::KnifeCut
    );
    assert!(!EdgeVisualRole::KnifeCut.allows_dash_animation());
    let mut called = false;
    engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Drop(pointer(LABELS[0], 1.2))),
        Default::default(),
        |_, _, request| {
            called = true;
            assert!(matches!(
                request.preview.intent,
                DropIntent::AttachToEdge {
                    label_slot: Some(0),
                    ..
                }
            ));
            DropCommitOutcome::Noop
        },
    );
    assert!(called);
    engine.dispatch(&mut store, enter(), Default::default());
    let mount = engine.begin_frame(&store, SIZE);
    let mut frame = engine.finish_frame(&store, mount, []);
    let mut hits = FrameHits::default();
    hits.push_label(edge, 1, Some(badge(LABELS[0])));
    assert!(engine.publish_frame_hits(&mut frame, hits));
    engine.dispatch(
        &mut store,
        CanvasInput::Tick { dt_secs: 0.01 },
        Default::default(),
    );
    assert_eq!(
        engine.presentation(&store).edge_attach_target(),
        Some((edge, Some(1)))
    );
}

#[test]
fn unversioned_native_and_drop_regions_expire_together() {
    let (mut engine, store, _, edge) = scene(EdgeDropMode::Attach);
    let mut raw = ReadOnly::new(store.graph().clone());
    let mount = engine.begin_frame(&raw, SIZE);
    let mut frame = engine.finish_frame(&raw, mount, []);
    let mut hits = FrameHits::default();
    hits.push_label(edge, 1, Some(badge(LABELS[1])));
    assert!(engine.publish_frame_hits(&mut frame, hits));
    let probe = |engine: &CanvasEngine, raw: &ReadOnly<Graph>| {
        evaluate_drop_zone(
            raw,
            engine.view(),
            LABELS[1].to_canvas_point(engine.viewport()).unwrap(),
            DragSubject::External("x"),
            &Default::default(),
            &Default::default(),
            engine.profile().drop,
            Default::default(),
            1.,
        )
        .target_edge
    };
    engine.dispatch(
        &mut raw,
        CanvasInput::PointerMove(pointer(LABELS[1], 1.)),
        Default::default(),
    );
    assert_eq!(engine.presentation(&raw).hovered_edge, Some(edge));
    assert_eq!(probe(&engine, &raw), Some(edge));
    raw.0.edges.get_mut(&edge).unwrap().extra_labels.clear();
    engine.sync(&raw);
    assert!(engine.edge_label_bounds_at(edge, 1).is_none());
    assert_eq!(probe(&engine, &raw), None);
}

#[test]
fn release_during_native_publication_gap_cannot_splice() {
    let (mut engine, mut store, _, _) = scene(EdgeDropMode::AttachOnLabelSpliceOnWire);
    let enter = ExternalDragInput::Enter {
        payload_id: "x".into(),
        sample: pointer(LABELS[0], 1.),
    };
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(enter),
        Default::default(),
    );
    assert!(engine.presentation(&store).edge_attach_target().is_some());
    let mount = engine.begin_frame(&store, SIZE);
    engine.finish_frame(&store, mount, []);
    engine.dispatch(
        &mut store,
        CanvasInput::Tick { dt_secs: 0.016 },
        Default::default(),
    );
    engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Drop(pointer(LABELS[0], 1.1))),
        Default::default(),
        |_, _, _| panic!("must wait for publication"),
    );
    assert!(!store.can_undo());
}

#[test]
fn missing_drop_label_publication_counts_once_per_accepted_frame() {
    let (mut engine, mut store, _, _) = scene(EdgeDropMode::AttachOnLabelSpliceOnWire);
    engine.dispatch(
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            payload_id: "x".into(),
            sample: pointer(LABELS[0], 1.),
        }),
        Default::default(),
    );
    let m = engine.begin_frame(&store, SIZE);
    engine.finish_frame(&store, m, []);
    assert!(engine.frame_protocol_status().awaiting_drop_label_publish);
    let m = engine.begin_frame(&store, SIZE);
    let mut f = engine.finish_frame(&store, m, []);
    assert!(engine.publish_frame_hits(&mut f, FrameHits::default()));
    engine.begin_frame(&store, SIZE);
    let counters = engine.frame_protocol_counters();
    assert_eq!(counters.unpublished_hit_frames, 1);
    assert_eq!(counters.missed_drop_label_publishes, 1);
}

#[test]
fn moves_during_publication_wait_for_labels_before_reprobing_or_releasing() {
    for external in [false, true] {
        for publish in [false, true] {
            let (mut engine, mut store, _, edge) = scene(EdgeDropMode::AttachOnLabelSpliceOnWire);
            let start = if external {
                CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                    payload_id: "excerpt".into(),
                    sample: pointer(CARD, 1.),
                })
            } else {
                CanvasInput::PointerDown(pointer(CARD, 1.))
            };
            let motion = |sample| {
                if external {
                    CanvasInput::ExternalDrag(ExternalDragInput::Move(sample))
                } else {
                    CanvasInput::PointerMove(sample)
                }
            };
            let ctx = InputContext::default();
            engine.dispatch(&mut store, start, ctx);
            engine.dispatch(&mut store, motion(pointer(LABELS[0], 1.1)), ctx);
            let mount = engine.begin_frame(&store, SIZE);
            let mut frame = engine.finish_frame(&store, mount, []);
            engine.dispatch(
                &mut store,
                motion(pointer(ViewPoint::new(2., 150.), 1.15)),
                ctx,
            );
            engine.dispatch(&mut store, CanvasInput::Tick { dt_secs: 0.016 }, ctx);
            engine.dispatch(&mut store, motion(pointer(WIRE, 1.2)), ctx);
            assert_eq!(
                engine.presentation(&store).edge_attach_target(),
                Some((edge, Some(0)))
            );
            if publish {
                let mut hits = FrameHits::default();
                hits.push_label(edge, 1, Some(badge(WIRE)));
                assert!(engine.publish_frame_hits(&mut frame, hits));
                engine.sync(&store);
                assert_eq!(
                    engine.presentation(&store).edge_attach_target(),
                    Some((edge, Some(1)))
                );
            } else {
                let sample = pointer(WIRE, 1.3);
                let release = if external {
                    CanvasInput::ExternalDrag(ExternalDragInput::Drop(sample))
                } else {
                    CanvasInput::PointerUp(sample)
                };
                engine.dispatch_with_drop_handler(&mut store, release, ctx, |_, _, _| {
                    panic!("unpublished label")
                });
                assert!(engine.presentation(&store).drop_preview.is_none());
                assert!(!store.can_undo());
            }
        }
    }
}

#[test]
fn workflow_presets_default_to_splice_and_round_trip_modes() {
    for mut rules in [
        CanvasProfile::workflow().drop,
        CanvasProfile::shader_graph().drop,
    ] {
        assert_eq!(rules.edge_drop_mode, EdgeDropMode::Splice);
        rules.set_edge_drop_mode(EdgeDropMode::Disabled);
        assert_eq!(rules.edge_drop_mode, EdgeDropMode::Disabled);
        let mut restored: DropPolicy =
            serde_json::from_value(serde_json::to_value(rules).unwrap()).unwrap();
        assert_eq!(restored.edge_drop_mode, EdgeDropMode::Disabled);
        for mode in [
            EdgeDropMode::Splice,
            EdgeDropMode::Attach,
            EdgeDropMode::AttachOnLabelSpliceOnWire,
        ] {
            restored.set_edge_drop_mode(mode);
            assert_eq!(restored.edge_drop_mode, mode);
        }
    }
}

#[test]
fn content_guard_catches_same_slot_text_changes_without_consuming_history() {
    let (_, mut store, _, edge) = scene(EdgeDropMode::Attach);
    let edit = |s: &str| GraphChange::SetEdgeExtraLabels {
        edge,
        labels: vec![EdgeLabel::new(s)],
    };
    store.apply_changes(&[edit("draft")]).unwrap();
    let base = store.revisions();
    let old = ChangeBatch::new(vec![edit("B")])
        .with_source_id(store.source_id())
        .with_expected_instance_id(store.instance_id().unwrap())
        .with_expected_topology_rev(base.topology)
        .with_expected_geometry_rev(base.geometry);
    let guarded = old.clone().with_expected_content_rev(base.content);
    store.apply_changes(&[edit("A")]).unwrap();
    let written = store.revisions();
    assert_eq!(written.geometry, base.geometry);
    assert_eq!(written.topology, base.topology);
    assert_ne!(written.content, base.content);
    assert!(matches!(
        store.apply_change_batch(&guarded),
        ApplyOutcome::Rejected(CommitError::StaleContent { expected, actual })
            if expected == base.content && actual == written.content
    ));
    assert_eq!(store.revisions(), written);
    assert_eq!(store.graph().edges[&edge].extra_labels[0].text, "A");
    assert!(store.undo());
    assert_eq!(store.graph().edges[&edge].extra_labels[0].text, "draft");
    assert!(store.redo());
    assert!(old.validate(&store).is_ok());
    assert!(matches!(
        store.apply_change_batch(&guarded.with_expected_content_rev(written.content)),
        ApplyOutcome::Rejected(CommitError::StaleContent { .. })
    ));
    let current = store.revisions();
    assert!(matches!(
        store.apply_change_batch(&old.with_expected_content_rev(current.content)),
        ApplyOutcome::Applied(_)
    ));
}

#[test]
fn content_stamp_serde_is_optional_and_round_trips() {
    let old = ChangeBatch::default();
    let plain = serde_json::to_value(&old).unwrap();
    assert!(plain.get("expected_content_rev").is_none());
    assert_eq!(serde_json::from_value::<ChangeBatch>(plain).unwrap(), old);
    let batch = old.with_expected_content_rev(17);
    let json = serde_json::to_string(&batch).unwrap();
    assert_eq!(serde_json::from_str::<ChangeBatch>(&json).unwrap(), batch);
}

#[test]
fn update_edge_data_is_o1_undoable_coalesced_and_content_only() {
    use std::cell::Cell;
    use std::rc::Rc;

    #[derive(Debug, Default, PartialEq, Eq)]
    struct Counted {
        value: String,
        clones: Rc<Cell<usize>>,
    }
    impl Clone for Counted {
        fn clone(&self) -> Self {
            self.clones.set(self.clones.get() + 1);
            Self {
                value: self.value.clone(),
                clones: Rc::clone(&self.clones),
            }
        }
    }

    let node_clones = Rc::new(Cell::new(0));
    let edge_clones = Rc::new(Cell::new(0));
    let mut graph: Graph<Counted, Counted, ()> = Graph::new();
    let mut ids = Vec::new();
    for i in 0..200 {
        ids.push(graph.add_node(Node::new(
            "card",
            CanvasPoint::new(i as f32 * 40.0, 0.0),
            Counted {
                value: format!("n{i}"),
                clones: Rc::clone(&node_clones),
            },
        )));
    }
    let mut edges = Vec::new();
    for pair in ids.windows(2) {
        let mut edge = Edge::between_nodes(pair[0], pair[1]);
        edge.data = Counted {
            value: "initial".into(),
            clones: Rc::clone(&edge_clones),
        };
        edges.push(graph.add_edge(edge));
    }
    let target = edges[10];
    let other = edges[11];
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    assert!(view.resolve_edge_route(&store, target).is_some());
    let rev0 = store.revisions();
    node_clones.set(0);
    edge_clones.set(0);

    let len = store
        .update_edge_data(target, |data| {
            data.value.push_str(":v1");
            data.value.len()
        })
        .unwrap();
    assert_eq!(len, "initial:v1".len());
    assert_eq!(node_clones.get(), 0);
    assert_eq!(edge_clones.get(), 2);
    let rev1 = store.revisions();
    assert_eq!(rev1.topology, rev0.topology);
    assert_eq!(rev1.geometry, rev0.geometry);
    assert_eq!(rev1.content, rev0.content + 1);

    // Content-only edits never dirty or invalidate cached routes in CanvasView.
    view.sync_graph(&store);
    assert!(view.cached_edge_route(target).is_some());

    // Missing edge fails cleanly without advancing revisions.
    assert!(matches!(
        store.update_edge_data(EdgeId::new(), |_| ()),
        Err(jellyflow::StoreError::MissingEdge(_))
    ));
    assert_eq!(store.revisions(), rev1);

    // Content guard catches update_edge_data bumps cleanly.
    let stale_batch = ChangeBatch::new(vec![GraphChange::SetEdgeExtraLabels {
        edge: target,
        labels: vec![EdgeLabel::new("late")],
    }])
    .with_expected_content_rev(rev0.content);
    assert!(matches!(
        store.apply_change_batch(&stale_batch),
        ApplyOutcome::Rejected(CommitError::StaleContent { expected, actual })
            if expected == rev0.content && actual == rev1.content
    ));

    // Undo and redo round-trip edge payload with content-only revision bumps.
    assert!(store.undo());
    assert_eq!(store.graph().edges[&target].data.value, "initial");
    assert_eq!(store.revisions().topology, rev0.topology);
    assert_eq!(store.revisions().geometry, rev0.geometry);
    assert!(store.redo());
    assert_eq!(store.graph().edges[&target].data.value, "initial:v1");

    // Coalesced edits on the same edge + key fold into one undo step; sealing or switching edge breaks coalescing.
    store
        .update_edge_data_coalesced(target, "note", |d| d.value = "a".into())
        .unwrap();
    store
        .update_edge_data_coalesced(target, "note", |d| d.value = "ab".into())
        .unwrap();
    store.seal_undo_group();
    store
        .update_edge_data_coalesced(target, "note", |d| d.value = "abc".into())
        .unwrap();
    store
        .update_edge_data_coalesced(other, "note", |d| d.value = "other".into())
        .unwrap();
    assert!(store.undo());
    assert_eq!(store.graph().edges[&other].data.value, "initial");
    assert_eq!(store.graph().edges[&target].data.value, "abc");
    assert!(store.undo());
    assert_eq!(store.graph().edges[&target].data.value, "ab");
    assert!(store.undo());
    assert_eq!(store.graph().edges[&target].data.value, "initial:v1");

    // Transaction combines update_edge_data with label changes in one undo step, rolls back on error,
    // and try_transaction_receipt_eq treats reverted payload edits as a no-op.
    let before_noop = store.revisions();
    let noop = store
        .try_transaction_receipt_eq::<jellyflow::StoreError>(|tx| {
            let original = tx.graph().edges[&target].data.value.clone();
            tx.update_edge_data(target, |d| d.value = "temp".into())?;
            tx.update_edge_data(target, |d| d.value = original)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(noop, ApplyOutcome::Noop);
    assert_eq!(store.revisions(), before_noop);

    let failed: Result<(), jellyflow::StoreError> = store.try_transaction(|tx| {
        tx.update_edge_data(target, |d| d.value = "rolled-back".into())?;
        Err(jellyflow::StoreError::MissingEdge(EdgeId::new()))
    });
    assert!(failed.is_err());
    assert_eq!(store.graph().edges[&target].data.value, "initial:v1");

    let combined = store
        .try_transaction_receipt::<jellyflow::StoreError>(|tx| {
            tx.apply_changes(&[GraphChange::SetEdgeExtraLabels {
                edge: target,
                labels: vec![EdgeLabel::new("evidence")],
            }])?;
            tx.update_edge_data(target, |d| d.value = "attached:p1".into())?;
            Ok(())
        })
        .unwrap();
    assert!(matches!(combined, ApplyOutcome::Applied(_)));
    assert_eq!(store.graph().edges[&target].data.value, "attached:p1");
    assert_eq!(store.graph().edges[&target].extra_labels.len(), 1);
    assert!(store.undo());
    assert_eq!(store.graph().edges[&target].data.value, "initial:v1");
    assert!(store.graph().edges[&target].extra_labels.is_empty());
}
