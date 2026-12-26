//! Mindmap editing and presentation invariants exercised through the public API.
use jellyflow::*;

const VIEWPORT: ViewSize = ViewSize::new(1000.0, 800.0);

fn card(id: u64, x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(80.0, 40.0))
}

fn input_context() -> InputContext {
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    context
}

fn pointer_at(pos: ViewPoint, viewport: ViewSize) -> PointerSample {
    PointerSample::new(
        pos,
        PointerButton::Left,
        ModifiersState::default(),
        viewport,
        0.0,
        1,
    )
}

fn pointer(pos: ViewPoint) -> PointerSample {
    pointer_at(pos, VIEWPORT)
}

fn press(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    pos: ViewPoint,
) -> CanvasEffects {
    engine.dispatch(
        target,
        CanvasInput::PointerDown(pointer(pos)),
        input_context(),
    )
}

fn start_drag(engine: &mut CanvasEngine, target: &mut impl GraphCommandTarget, pos: ViewPoint) {
    assert_eq!(
        press(engine, target, pos).capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
}

fn drag_move(engine: &mut CanvasEngine, target: &mut impl GraphCommandTarget, pos: ViewPoint) {
    assert!(
        engine
            .dispatch(
                target,
                CanvasInput::PointerMove(pointer(pos)),
                input_context()
            )
            .redraw
    );
}

fn release(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    pos: ViewPoint,
) -> CanvasEffects {
    engine.dispatch(
        target,
        CanvasInput::PointerUp(pointer(pos)),
        input_context(),
    )
}

fn key(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    logical: LogicalKey,
    modifiers: ModifiersState,
) -> CanvasEffects {
    engine.dispatch(
        target,
        CanvasInput::Key(KeySample::new(logical, modifiers)),
        input_context(),
    )
}

fn tick(
    engine: &mut CanvasEngine,
    target: &mut impl GraphCommandTarget,
    dt_secs: f32,
) -> CanvasEffects {
    engine.dispatch(target, CanvasInput::Tick { dt_secs }, input_context())
}

fn frame(
    engine: &mut CanvasEngine,
    source: &impl GraphSource,
    viewport_size: ViewSize,
) -> FramePlan {
    let mount = engine.begin_frame(source, viewport_size);
    engine.finish_frame(source, mount, [])
}
fn applied(outcome: ApplyOutcome) -> ChangeReceipt {
    let ApplyOutcome::Applied(receipt) = outcome else {
        panic!("expected an applied command, got {outcome:?}");
    };
    receipt
}

fn probe_drop(
    source: &impl GraphSource,
    view: &CanvasView,
    point: CanvasPoint,
    branch_excluded: &[NodeId],
    policy: DropPolicy,
) -> DropPreview {
    evaluate_drop_zone(
        source,
        view,
        point,
        DragSubject::External("excerpt"),
        &branch_excluded.iter().copied().collect(),
        &Default::default(),
        policy,
        ModifiersState::default(),
        view.viewport().zoom,
    )
}

#[test]
fn cross_wing_insert_preserves_hidden_and_opposite_siblings_and_undo() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 400., 200.));
    let first = graph.add_node(card(2, 100., 100.).with_branch_parent(parent, 10));
    let opposite = graph.add_node(card(3, 700., 100.).with_branch_parent(parent, 20));
    let mut hidden = card(4, 100., 160.).with_branch_parent(parent, 30);
    hidden.hidden = true;
    let secret = graph.add_node(hidden);
    let last = graph.add_node(card(5, 100., 220.).with_branch_parent(parent, 40));
    let moving = graph.add_node(
        card(6, 700., 220.)
            .with_branch_parent(parent, 50)
            .with_branch_side(BranchSide::Right),
    );
    let mut store = GraphStore::new(graph.clone());
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.sync(&store);
    let probe = |x| {
        probe_drop(
            &store,
            engine.view(),
            CanvasPoint::new(x, 120.),
            &[],
            engine.profile().drop,
        )
        .intent
    };
    assert!(matches!(
        probe(101.),
        DropIntent::AsChild {
            side: BranchSide::Left,
            ..
        }
    ));
    assert!(!matches!(probe(179.), DropIntent::AsChild { .. }));
    start_drag(&mut engine, &mut store, ViewPoint::new(740., 240.));
    let point = ViewPoint::new(140., 222.);
    drag_move(&mut engine, &mut store, point);
    assert!(
        matches!(engine.presentation(&store).drop_preview.unwrap().intent,DropIntent::InsertSibling{side:Some(BranchSide::Left),before_node:Some(a),after_node:Some(b),..} if (a,b)==(first,last))
    );
    applied(
        release(&mut engine, &mut store, point)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert_eq!(store.graph().nodes[&moving].branch_side, BranchSide::Left);
    assert_eq!(
        engine.view().branch_children(Some(parent)),
        [first, opposite, secret, moving, last]
    );
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
}

#[test]
fn inherited_vertical_layout_rotates_sibling_and_child_zones() {
    for (mode, end, other) in [
        (BranchLayoutMode::TopDown, 239., 201.),
        (BranchLayoutMode::BottomUp, 201., 239.),
    ] {
        let mut graph: Graph = Graph::new();
        let parent = graph.add_node(card(1, 100., 100.).with_branch_layout(mode));
        let child = graph.add_node(card(2, 200., 200.).with_branch_parent(parent, 0));
        let mut view = CanvasView::new();
        view.sync_graph(&graph);
        let probe = |x, y| {
            probe_drop(
                &graph,
                &view,
                CanvasPoint::new(x, y),
                &[],
                CanvasProfile::mindmap().drop,
            )
            .intent
        };
        for x in [201., 279.] {
            let DropIntent::InsertSibling {
                indicator_start: a,
                indicator_end: b,
                side,
                ..
            } = probe(x, 220.)
            else {
                panic!("missing sibling band")
            };
            assert_eq!(side, None);
            assert_eq!(a.x, b.x);
            assert!(a.y < b.y);
        }
        assert!(matches!(probe(240.,end),DropIntent::AsChild{parent,..} if parent==child));
        assert!(matches!(probe(240., other), DropIntent::Canvas { .. }));
        let mut policy = CanvasProfile::mindmap().drop;
        policy.external_child_zone = Some(ChildDropZoneMode::ExternalSideBadge {
            width_px: 64.,
            height_px: 24.,
            gap_px: 8.,
        });
        let y = if mode == BranchLayoutMode::TopDown {
            260.
        } else {
            180.
        };
        let badge = probe_drop(&graph, &view, CanvasPoint::new(240., y), &[], policy);
        assert!(
            matches!(badge.intent,DropIntent::AsChild{parent,side:BranchSide::Auto} if parent==child)
        );
        assert_eq!(badge.side_badges_iter().count(), 1);
    }
}

fn external(point: ViewPoint) -> CanvasInput {
    CanvasInput::ExternalDrag(ExternalDragInput::Enter {
        payload_id: "card".into(),
        sample: pointer(point),
    })
}

#[test]
fn hysteresis_uses_current_screen_pixels_and_revalidates_target_and_payload() {
    let mut graph: Graph = Graph::new();
    let target = graph.add_node(card(1, 200., 200.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    for zoom in [1., 2.] {
        engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), zoom).unwrap());
        let sample = |offset| ViewPoint::new(240. * zoom, 209.6 * zoom + offset);
        engine.dispatch(&mut store, external(sample(-1.)), input_context());
        for (offset, held) in [(2., true), (5., true), (7., false)] {
            engine.dispatch(
                &mut store,
                CanvasInput::ExternalDrag(ExternalDragInput::Move(pointer(sample(offset)))),
                input_context(),
            );
            assert_eq!(
                matches!(
                    engine.presentation(&store).drop_preview.unwrap().intent,
                    DropIntent::InsertSibling { .. }
                ),
                held
            );
        }
        engine.dispatch(&mut store, external(sample(-1.)), input_context());
        engine.dispatch(&mut store, external(sample(2.)), input_context());
        assert!(!matches!(
            engine.presentation(&store).drop_preview.unwrap().intent,
            DropIntent::InsertSibling { .. }
        ));
    }
    engine.dispatch(
        &mut store,
        external(ViewPoint::new(480., 402.)),
        input_context(),
    );
    applied(
        store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Delete {
            nodes: vec![target],
            edges: vec![],
        }])),
    );
    engine.sync(&store);
    assert!(matches!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::Canvas { .. }
    ));
}

#[test]
fn structural_hover_tracks_child_transitions_leave_occlusion_and_delete() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 100., 180.));
    let upper = graph.add_node(card(2, 400., 100.).with_branch_parent(parent, 1));
    let lower = graph.add_node(card(3, 400., 300.).with_branch_parent(parent, 2));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
    );
    frame(&mut engine, &store, VIEWPORT);
    let over = |y| CanvasInput::PointerMove(pointer(ViewPoint::new(300., y)));
    let check = |engine: &mut CanvasEngine, store: &mut GraphStore, input, expected| {
        let effects = engine.dispatch(store, input, input_context());
        assert!(
            matches!(effects.events.as_slice(),
                [CanvasEvent::HoverChanged { structural_branch, edge: None, .. }] | [CanvasEvent::NodeFoldToggled{..}, CanvasEvent::HoverChanged { structural_branch, edge: None, .. }] if *structural_branch == expected
            ),
            "{:?}",
            effects.events
        );
        assert_eq!(
            engine.presentation(store).hovered_structural_branch,
            expected
        );
    };
    check(&mut engine, &mut store, over(120.), Some(upper));
    assert!(
        engine
            .dispatch(&mut store, over(120.), input_context())
            .events
            .is_empty()
    );
    check(&mut engine, &mut store, over(320.), Some(lower));
    check(&mut engine, &mut store, CanvasInput::PointerLeave, None);
    check(&mut engine, &mut store, over(120.), Some(upper));
    engine.set_occluders(&[ViewRect::new(
        ViewPoint::new(290., 110.),
        ViewSize::new(20., 20.),
    )]);
    check(&mut engine, &mut store, over(120.), None);
    engine.set_occluders(&[]);
    check(&mut engine, &mut store, over(120.), Some(upper));
    applied(engine.command(
        &mut store,
        vec![GraphChange::Delete {
            nodes: vec![upper],
            edges: vec![],
        }],
    ));
    check(&mut engine, &mut store, over(120.), None);
    check(&mut engine, &mut store, over(320.), Some(lower));
    engine.register_overlay(
        OverlayId::new(1),
        ViewRect::new(ViewPoint::new(290., 310.), ViewSize::new(20., 20.)),
        None,
    );
    check(
        &mut engine,
        &mut store,
        CanvasInput::Tick { dt_secs: 0. },
        None,
    );
    frame(&mut engine, &store, VIEWPORT);
    check(&mut engine, &mut store, over(320.), Some(lower));
    assert!(engine.set_view_collapsed(&store, parent, Some(true)));
    check(
        &mut engine,
        &mut store,
        CanvasInput::Tick { dt_secs: 0. },
        None,
    );
}

#[test]
fn derived_projection_is_typed_and_fork_trunks_are_paint_only() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 100., 180.));
    let child = graph.add_node(card(2, 400., 180.).with_branch_parent(parent, 1));
    let sibling = graph.add_node(card(3, 400., 300.).with_branch_parent(parent, 2));
    let x = graph.add_node(card(4, 100., 450.));
    let y = graph.add_node(card(5, 400., 450.));
    let authored =
        graph.add_edge(Edge::between_nodes(x, y).with_id(EdgeId::from_u128(child.as_u128())));
    let legacy = graph.add_edge(Edge::between_nodes(parent, child).with_kind(EdgeKind::Structural));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
    );
    let plan = frame(&mut engine, &store, VIEWPORT);
    let paint = &plan.edge_plan;
    assert_eq!(paint.shared_trunks.len(), 1);
    let t = &paint.shared_trunks[0];
    assert_eq!(t.group.parent, parent);
    let commands = paint.trunk_commands(t).unwrap();
    assert_eq!(commands.len(), 4);
    assert!(
        matches!(commands,[jellyflow::PathCommand::MoveTo(a),jellyflow::PathCommand::LineTo(b),jellyflow::PathCommand::MoveTo(c),jellyflow::PathCommand::LineTo(d)] if a.y==b.y && b==c && c.x==d.x)
    );
    assert_eq!(paint.resting_edges.len(), 3);
    assert!(
        paint
            .resting_edges
            .iter()
            .any(|i| i.view_edge == ViewEdgeId::Authored(authored)
                && i.authored_edge() == Some(authored))
    );
    for id in [child, sibling] {
        let item = paint
            .resting_edges
            .iter()
            .find(|i| i.view_edge == ViewEdgeId::Structural(id))
            .unwrap();
        assert!(item.is_derived_structural());
        assert_eq!(item.authored_edge(), None);
        assert_eq!(
            (
                item.source,
                item.target,
                item.root_branch,
                item.branch_depth
            ),
            (parent, id, Some(id), 1)
        );
    }
    let midpoint = ViewPoint::new(300., 200.);
    let hit = |p| plan.hit_plan.pick(engine.view(), &store, p);
    assert_eq!(hit(midpoint), HitTarget::StructuralBranch(child));
    assert!(!matches!(
        hit(ViewPoint::new(194., 200.)),
        HitTarget::StructuralBranch(_) | HitTarget::Edge(_)
    ));
    assert_eq!(hit(ViewPoint::new(300., 470.)), HitTarget::Edge(authored));
    let mut standalone = engine.view().clone();
    assert_eq!(
        standalone.pick_view_edge(&store, midpoint, 8.),
        Some(ViewEdgeId::Structural(child))
    );
    assert_eq!(
        standalone.pick_layer(&store, midpoint, 8., 8.),
        CanvasHitTarget::StructuralBranch(child)
    );
    let mini = build_minimap_scene(
        &store,
        engine.view(),
        &plan.presentation,
        VIEWPORT,
        plan.minimap_projection.unwrap(),
        MiniMapOptions::with_edges(true),
    );
    assert_eq!(mini.edges.len(), 3);
    press(&mut engine, &mut store, midpoint);
    release(&mut engine, &mut store, midpoint);
    assert!(
        engine
            .view()
            .selection()
            .structural_branches
            .contains(&child)
    );
    assert!(engine.view().selection().edges.is_empty());
    engine.set_emphasis_mode(EmphasisMode::SelectionNeighborhood { hops: 1 });
    let selected = frame(&mut engine, &store, VIEWPORT);
    assert_eq!(selected.branch_reconnect_knobs().len(), 1);
    assert_eq!(selected.branch_reconnect_knobs()[0].0, child);
    let reach = engine.view().resolve_emphasis(&store).unwrap();
    assert!(reach.nodes.contains(&sibling));
    assert!(!reach.nodes.contains(&x));
    let effect = key(
        &mut engine,
        &mut store,
        LogicalKey::Delete,
        Default::default(),
    );
    assert!(
        effect
            .events
            .iter()
            .any(|e| matches!(e,CanvasEvent::BranchesDetached{nodes} if nodes==&[child]))
    );
    assert!(engine.view().selection().is_empty());
    assert_eq!(store.node(child).unwrap().branch_parent, None);
    assert!(store.edge(authored).is_some() && store.edge(legacy).is_some());
    let next = frame(&mut engine, &store, VIEWPORT);
    assert!(engine.view().structural_route(child).is_none());
    assert!(!matches!(
        next.hit_plan.pick(engine.view(), &store, midpoint),
        HitTarget::StructuralBranch(_) | HitTarget::Edge(_)
    ));
    assert!(store.undo());
    engine.sync(&store);
    engine.set_tool_mode(ToolMode::Cut);
    start_drag(&mut engine, &mut store, ViewPoint::new(300., 160.));
    drag_move(&mut engine, &mut store, ViewPoint::new(300., 240.));
    let effect = release(&mut engine, &mut store, ViewPoint::new(300., 240.));
    assert!(
        effect
            .events
            .iter()
            .any(|e| matches!(e,CanvasEvent::BranchesDetached{nodes} if nodes==&[child]))
    );
    assert_eq!(store.node(child).unwrap().branch_parent, None);
    assert!(store.edge(authored).is_some());
}

#[test]
fn explicit_structural_delete_requires_exact_parent_child_relationship() {
    for matching in [true, false] {
        let mut graph: Graph = Graph::new();
        let root = graph.add_node(card(1, 100., 100.));
        let child = graph.add_node(card(2, 400., 100.).with_branch_parent(root, 0));
        let other = graph.add_node(card(3, 100., 300.));
        let edge = graph.add_edge(
            Edge::between_nodes(if matching { root } else { other }, child)
                .with_kind(EdgeKind::Structural),
        );
        let mut store = GraphStore::new(graph.clone());
        let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
        let mut selection = Selection::default();
        selection.edges.insert(edge);
        engine.set_selection(&store, selection);
        let effects = key(
            &mut engine,
            &mut store,
            LogicalKey::Delete,
            Default::default(),
        );
        assert_eq!(
            effects
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::BranchesDetached { .. })),
            matching
        );
        assert!(store.edge(edge).is_none());
        assert_eq!(store.node(child).unwrap().branch_parent.is_none(), matching);
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
    }
}

#[test]
fn structural_reconnect_accepts_only_parent_end_and_rejects_cycles() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 100., 150.));
    let child = graph.add_node(card(2, 400., 150.).with_branch_parent(parent, 1));
    graph.add_node(card(3, 700., 150.).with_branch_parent(child, 0));
    let other = graph.add_node(card(4, 100., 400.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    let new_parent = ViewPoint::new(140., 420.);
    for (x, destination, expected) in [
        (395., new_parent, parent),
        (185., ViewPoint::new(740., 170.), parent),
        (185., new_parent, other),
    ] {
        start_drag(&mut engine, &mut store, ViewPoint::new(x, 170.));
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(destination)),
            input_context(),
        );
        let active = frame(&mut engine, &store, VIEWPORT);
        assert!(active.presentation.connection_preview.is_none());
        assert_eq!(active.presentation.branch_reconnect.is_some(), x == 185.);
        release(&mut engine, &mut store, destination);
        assert_eq!(store.node(child).unwrap().branch_parent, Some(expected));
        assert!(store.graph().edges.is_empty());
    }
}

#[test]
fn external_drop_is_validated_and_consumed_exactly_once() {
    let point = ViewPoint::new(250., 260.);
    for case in 0..6 {
        let mut graph: Graph = Graph::new();
        let node = graph.add_node(card(1, 200., 240.));
        let mut store = GraphStore::new(graph.clone());
        let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
        engine.dispatch(&mut store, external(point), input_context());
        let revs = store.revisions();
        if case == 5 {
            applied(
                store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::MoveNodes(vec![(
                    node,
                    CanvasPoint::new(300., 400.),
                )])])),
            );
        }
        let mut calls = 0;
        let effects = engine.dispatch_with_drop_handler(
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Drop(pointer(point))),
            input_context(),
            |target, _, req| {
                calls += 1;
                assert_eq!(req.external_payload_id.as_deref(), Some("card"));
                assert_eq!(
                    (req.drag_delta, req.raw_delta),
                    (CanvasPoint::default(), CanvasPoint::default())
                );
                assert!(req.drag_roots.is_empty() && req.dragging_nodes.is_empty());
                assert_eq!(req.default_batch.source_id, Some(target.source_id()));
                assert_eq!(req.default_batch.expected_geometry_rev, Some(revs.geometry));
                assert_eq!(req.default_batch.expected_topology_rev, Some(revs.topology));
                match case {
                    0 => DropCommitOutcome::Unhandled,
                    1 => DropCommitOutcome::Noop,
                    2 => DropCommitOutcome::Rejected(CommitError::ReadOnly),
                    3 | 4 => {
                        let outcome = target
                            .try_transaction_receipt::<StoreError>(|tx| {
                                tx.add_node_with_ports(
                                    card(2, 300., 240.).with_branch_parent(node, 1),
                                    [],
                                )?;
                                Ok(())
                            })
                            .unwrap();
                        DropCommitOutcome::Committed {
                            receipt: applied(outcome),
                            semantic_completed: case == 3,
                        }
                    }
                    _ => panic!("stale request reached handler"),
                }
            },
        );
        assert_eq!(calls, usize::from(case != 5));
        assert_eq!(effects.drop_handled, case != 0);
        assert_eq!(
            effects
                .events
                .iter()
                .filter(|e| matches!(e, CanvasEvent::DropCommitted { .. }))
                .count(),
            usize::from(case == 3)
        );
        assert_eq!(
            effects
                .events
                .iter()
                .filter(|e| matches!(e, CanvasEvent::DropRequested { .. }))
                .count(),
            usize::from(case != 5)
        );
        match case {
            0 | 1 => assert!(matches!(
                effects.last_apply_outcome().cloned(),
                Some(ApplyOutcome::Noop)
            )),
            2 | 5 => assert!(matches!(
                effects.last_apply_outcome().cloned(),
                Some(ApplyOutcome::Rejected(_))
            )),
            _ => {
                assert_eq!(
                    applied(effects.last_apply_outcome().cloned().unwrap()).base_revisions,
                    Some(revs)
                );
                assert_eq!(
                    engine.view().branch_children(Some(node)),
                    [NodeId::from_u64(2)]
                );
                assert!(store.undo());
            }
        }
        if case != 5 {
            assert_eq!(store.graph(), &graph);
        }
    }
}

#[test]
fn receipt_discontinuity_rescans_even_when_the_reported_delta_omits_a_move() {
    for case in 0..6 {
        let mut graph: Graph = Graph::new();
        let node = graph.add_node(card(1, 200., 200.));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
        let point = ViewPoint::new(250., 220.);
        let moved = CanvasPoint::new(300., 500.);
        engine.dispatch(&mut store, external(point), input_context());
        engine.dispatch_with_drop_handler(
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Drop(pointer(point))),
            input_context(),
            |target, _, _| {
                let mut receipt = applied(target.apply_change_batch(&ChangeBatch::new(vec![
                    GraphChange::MoveNodes(vec![(node, moved)]),
                ])));
                receipt.delta.dirty_nodes.clear();
                receipt.delta.hierarchy_changed = true;
                match case {
                    0 => receipt.base_revisions = None,
                    1 => receipt.base_revisions.as_mut().unwrap().geometry += 1,
                    2 => receipt.document = GraphId::from_u64(8),
                    3 => receipt.revisions.content += 1,
                    4 => receipt.base_revisions.as_mut().unwrap().content += 1,
                    _ => receipt.full_resync = true,
                }
                DropCommitOutcome::Committed {
                    receipt,
                    semantic_completed: false,
                }
            },
        );
        assert_eq!(engine.view().doc_pos(node), Some(moved));
    }
}

#[test]
fn blank_canvas_request_preserves_raw_and_snapped_delta_and_optional_detach() {
    for detach in [false, true] {
        let mut graph: Graph = Graph::new();
        let parent = graph.add_node(card(1, 100., 100.));
        let node = graph.add_node(card(2, 300., 100.).with_branch_parent(parent, 0));
        let mut store = GraphStore::new(graph.clone());
        let mut profile = CanvasProfile::mindmap();
        profile.drop.enable_detach_zone = detach;
        profile.gestures.grid_snap = Some(CanvasSize::new(20., 20.));
        profile.gestures.alignment_snap_px = None;
        let mut engine = CanvasEngine::new(profile);
        let end = ViewPoint::new(543., 337.);
        start_drag(&mut engine, &mut store, ViewPoint::new(340., 120.));
        drag_move(&mut engine, &mut store, end);
        let effects = engine.dispatch_with_drop_handler(
            &mut store,
            CanvasInput::PointerUp(pointer(end)),
            input_context(),
            |target, _, req| {
                assert_eq!(req.raw_delta, CanvasPoint::new(203., 217.));
                assert_eq!(req.drag_delta, CanvasPoint::new(200., 220.));
                assert_eq!(req.drag_roots, [node]);
                assert_eq!(
                    req.default_batch.expected_geometry_rev,
                    Some(target.revisions().geometry)
                );
                assert_eq!(
                    matches!(req.preview.intent, DropIntent::DetachBranch { .. }),
                    detach
                );
                DropCommitOutcome::Unhandled
            },
        );
        assert!(effects.drop_handled);
        assert_eq!(store.node(node).unwrap().pos, CanvasPoint::new(500., 320.));
        assert_eq!(store.node(node).unwrap().branch_parent.is_none(), detach);
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
    }
}

#[test]
fn resting_layout_accepts_measurements_and_drag_grabs_presented_origin() {
    let mut graph: Graph = Graph::new();
    let doc = CanvasPoint::new(50., 100.);
    let rest = CanvasPoint::new(350., 250.);
    let node = graph.add_node(Node::new("card", doc, ()));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    engine.sync(&store);
    assert!(engine.set_view_layout_overrides(node, [(node, rest)], false));
    let mount = engine.begin_frame(&store, VIEWPORT);
    let card = &mount.foreground_nodes[0];
    assert_eq!(card.pos, rest);
    assert!(card.accepts_canonical_measurement());
    let size = CanvasSize::new(120., 60.);
    engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            node,
            size,
            PortMeasurement::Unreported,
        )],
    );
    assert_eq!(
        engine.view().node_rect(&store, node),
        Some(CanvasRect::new(rest, size))
    );
    assert_eq!(engine.view().doc_pos(node), Some(doc));
    assert_eq!(engine.capture_layout_snapshot(&store)[&node], rest);
    start_drag(&mut engine, &mut store, ViewPoint::new(400., 280.));
    drag_move(&mut engine, &mut store, ViewPoint::new(420., 300.));
    let pos = CanvasPoint::new(370., 270.);
    assert_eq!(engine.presented_pos(node), Some(pos));
    assert_eq!(
        frame(&mut engine, &store, VIEWPORT).foreground_nodes[0].pos,
        pos
    );
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());
    assert_eq!(engine.presented_pos(node), Some(rest));
    start_drag(&mut engine, &mut store, ViewPoint::new(400., 280.));
    let end = ViewPoint::new(420., 300.);
    drag_move(&mut engine, &mut store, end);
    applied(
        release(&mut engine, &mut store, end)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    let doc = doc + CanvasPoint::new(20., 20.);
    assert_eq!(engine.view().doc_pos(node), Some(doc));
    assert!(engine.set_focus_root(&store, Some(node)));
    assert_eq!(engine.presented_pos(node), Some(doc));
}

#[test]
fn stationary_preview_does_not_probe_its_own_spring() {
    let mut graph: Graph = Graph::new();
    let moving = graph.add_node(card(1, 100., 100.));
    let target = graph.add_node(card(2, 400., 200.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    let point = ViewPoint::new(440., 202.);
    let ghost = CanvasPoint::new(600., 400.);
    start_drag(&mut engine, &mut store, ViewPoint::new(140., 120.));
    let mut callbacks = 0;
    for i in 0..150 {
        let input = match i {
            0 | 30 => CanvasInput::PointerMove(pointer(point)),
            10 => {
                let mut mods = ModifiersState::default();
                mods.alt = true;
                CanvasInput::ModifiersChanged(mods)
            }
            _ => CanvasInput::Tick { dt_secs: 1. / 60. },
        };
        engine.dispatch_with_handlers(
            &mut store,
            input,
            input_context(),
            |_, view, preview, roots| {
                callbacks += 1;
                assert_eq!(roots, [moving]);
                assert_eq!(preview.target_node, Some(target));
                assert_eq!(
                    view.view_resting_pos(target),
                    Some(CanvasPoint::new(400., 200.))
                );
                Some([(target, ghost)].into_iter().collect())
            },
            |_, _, _| unreachable!(),
        );
        assert_eq!(
            engine.drop_probe_pos(target),
            Some(CanvasPoint::new(400., 200.))
        );
        assert!(matches!(
            engine.presentation(&store).drop_preview.unwrap().intent,
            DropIntent::InsertSibling { .. }
        ));
        if i == 1 {
            assert!(engine.needs_tick());
            assert_ne!(engine.presented_pos(target), engine.drop_probe_pos(target));
        }
    }
    assert_eq!(callbacks, 1);
    assert_eq!(engine.presented_pos(target), Some(ghost));
    assert!(!engine.needs_tick());
    engine.dispatch(&mut store, CanvasInput::PointerCancel, input_context());
    assert!(engine.view().drag_preview_overrides().is_empty());
    assert_eq!(engine.presented_pos(target), Some(ghost));
    assert!(engine.needs_tick());
    for _ in 0..20 {
        tick(&mut engine, &mut store, 0.05);
    }
    assert_eq!(engine.presented_pos(target), engine.drop_probe_pos(target));
    assert!(!tick(&mut engine, &mut store, 1.).needs_tick);
}

#[test]
fn deleted_layout_root_and_document_switch_clear_transient_motion() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 100., 100.));
    let child = graph.add_node(card(2, 400., 100.).with_branch_parent(root, 0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    engine.sync(&store);
    let map = || [(child, CanvasPoint::new(600., 400.))];
    engine.set_view_layout_overrides(root, map(), true);
    assert!(engine.needs_tick());
    applied(engine.command(
        &mut store,
        vec![GraphChange::Delete {
            nodes: vec![root],
            edges: vec![],
        }],
    ));
    assert!(engine.view().view_layout_overrides().is_empty());
    assert_eq!(
        engine.presented_pos(child),
        Some(CanvasPoint::new(400., 100.))
    );
    assert!(!engine.needs_tick());
    engine.set_drag_preview_overrides(map(), true);
    assert!(engine.needs_tick());
    let mut other: Graph = Graph::new();
    other.add_node(card(2, 300., 100.));
    engine.sync(&other);
    assert_eq!(
        engine.presented_pos(child),
        Some(CanvasPoint::new(300., 100.))
    );
    assert!(engine.view().drag_preview_overrides().is_empty());
    assert!(!engine.needs_tick());
}

#[test]
fn deleting_a_selected_child_and_its_connector_does_not_emit_detach() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 100., 100.));
    let child = graph.add_node(card(2, 400., 100.).with_branch_parent(root, 0));
    let mut store = GraphStore::new(graph.clone());
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    let mut selection = Selection::default();
    selection.nodes.insert(child);
    selection.structural_branches.insert(child);
    engine.set_selection(&store, selection);
    let effects = key(
        &mut engine,
        &mut store,
        LogicalKey::Delete,
        Default::default(),
    );
    applied(effects.last_apply_outcome().cloned().unwrap());
    assert!(
        !effects
            .events
            .iter()
            .any(|e| matches!(e, CanvasEvent::BranchesDetached { .. }))
    );
    assert!(store.node(child).is_none());
    assert!(engine.view().selection().is_empty());
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
}

#[test]
fn changing_auto_wing_reorients_deep_descendants_and_preserves_independent_layouts() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 400., 100.));
    let anchor = graph.add_node(card(2, 550., 100.).with_branch_parent(root, 1));
    let middle = graph.add_node(card(3, 700., 100.).with_branch_parent(anchor, 1));
    let end = graph.add_node(card(4, 850., 100.).with_branch_parent(middle, 1));
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    engine.sync(&graph);
    let side = |engine: &CanvasEngine| {
        engine
            .view()
            .structural_route(end)
            .unwrap()
            .endpoints
            .source
            .position
    };
    assert_eq!(side(&engine), HandlePosition::Right);
    engine.set_view_layout_overrides(root, [(anchor, CanvasPoint::new(200., 100.))], false);
    assert_eq!(side(&engine), HandlePosition::Left);
    engine.clear_view_layout_overrides(Some(root), false);
    assert_eq!(side(&engine), HandlePosition::Right);
}

#[test]
fn legacy_selections_and_sibling_previews_deserialize_without_new_fields() {
    let selection: Selection = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).unwrap();
    assert!(selection.is_empty());
    let mut graph: Graph = Graph::new();
    graph.add_node(card(1, 100., 100.));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let preview = probe_drop(
        &graph,
        &view,
        CanvasPoint::new(120., 101.),
        &[],
        CanvasProfile::mindmap().drop,
    );
    let mut json = serde_json::to_value(preview.intent).unwrap();
    assert!(json.as_object_mut().unwrap().remove("side").is_some());
    assert!(matches!(
        serde_json::from_value::<DropIntent>(json).unwrap(),
        DropIntent::InsertSibling { side: None, .. }
    ));
}

#[test]
fn history_tears_down_ghost_and_layout_even_during_external_drag() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(1, 100., 100.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    applied(engine.command(
        &mut store,
        vec![GraphChange::MoveNodes(vec![(
            id,
            CanvasPoint::new(300., 100.),
        )])],
    ));
    for redo in [false, true] {
        engine.set_view_layout_overrides(id, [(id, CanvasPoint::new(400., 200.))], true);
        engine.dispatch(
            &mut store,
            external(ViewPoint::new(340., 120.)),
            input_context(),
        );
        engine.set_drag_preview_overrides([(id, CanvasPoint::new(600., 300.))], true);
        assert!(engine.needs_tick());
        let effects = key(
            &mut engine,
            &mut store,
            LogicalKey::Char('z'),
            ModifiersState::new(redo, false, false, false, true),
        );
        applied(effects.last_apply_outcome().cloned().unwrap());
        assert!(effects.needs_tick);
        assert!(engine.view().drag_preview_overrides().is_empty());
        for _ in 0..20 {
            tick(&mut engine, &mut store, 0.05);
        }
        assert_eq!(
            engine.presented_pos(id),
            Some(CanvasPoint::new(if redo { 300. } else { 100. }, 100.))
        );
        assert!(engine.view().view_layout_overrides().is_empty());
        assert!(engine.view().drag_preview_overrides().is_empty());
        assert!(engine.presentation(&store).drop_preview.is_none());
        assert!(!engine.needs_tick());
    }
}

#[test]
fn deleting_hoisted_root_with_resting_overrides_repairs_direct_view_before_routing() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 100., 150.));
    let focus = graph.add_node(card(2, 300., 150.).with_branch_parent(parent, 0));
    let child = graph.add_node(card(3, 500., 150.).with_branch_parent(focus, 0));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.set_structural_connectors(CanvasProfile::mindmap_derived().scene.structural_connectors);
    view.sync_graph(&store);
    view.set_focus_root(&store, Some(focus));
    view.set_view_layout_overrides(
        focus,
        [
            (focus, CanvasPoint::new(350., 200.)),
            (parent, CanvasPoint::new(150., 200.)),
            (child, CanvasPoint::new(550., 200.)),
        ],
    );
    let receipt = applied(
        store.apply_change_batch(&ChangeBatch::new(vec![GraphChange::Delete {
            nodes: vec![focus],
            edges: vec![],
        }])),
    );
    view.sync_delta(&store, &receipt.delta);
    assert!(view.view_layout_overrides().is_empty());
    assert_eq!(view.focus_root(), None);
    assert_eq!(view.view_resting_pos(parent), view.doc_pos(parent));
    assert_eq!(view.view_resting_pos(child), view.doc_pos(child));
    assert!(view.structural_route(focus).is_none());
    assert_eq!(
        view.structural_route(child).map(|r| r.parent),
        store.node(child).unwrap().branch_parent
    );
}

#[test]
fn resize_commits_only_anchor_displacement_under_resting_overrides() {
    for (origin, handle, dx, expected) in [
        (0., ResizeHandle::Right, 40., 0.),
        (0., ResizeHandle::Left, -40., -40.),
        (0.5, ResizeHandle::Right, 40., 20.),
        (0.25, ResizeHandle::Left, -40., -30.),
    ] {
        let mut graph: Graph = Graph::new();
        let id = graph.add_node(
            card(1, 100., 150.)
                .with_origin((origin, 0.5))
                .with_resizable(true),
        );
        let mut store = GraphStore::new(graph.clone());
        let mut profile = CanvasProfile::mindmap();
        profile.scene.resize_handle_style = jellyflow::ResizeHandleStyle::EightHandles;
        let mut engine = CanvasEngine::new(profile);
        engine.select_node(&store, Some(id));
        engine.set_view_layout_overrides(id, [(id, CanvasPoint::new(500., 300.))], false);
        let start = frame(&mut engine, &store, VIEWPORT)
            .resize_handles()
            .iter()
            .find(|h| h.handle == handle)
            .unwrap()
            .screen_pos;
        let end = ViewPoint::new(start.x + dx, start.y);
        start_drag(&mut engine, &mut store, start);
        drag_move(&mut engine, &mut store, end);
        applied(
            release(&mut engine, &mut store, end)
                .last_apply_outcome()
                .cloned()
                .unwrap(),
        );
        assert_eq!(
            store.node(id).unwrap().pos,
            CanvasPoint::new(100. + expected, 150.)
        );
        assert_eq!(
            store
                .node(id)
                .unwrap()
                .sizing
                .explicit_size()
                .unwrap()
                .width,
            120.
        );
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
    }
}

#[test]
fn expanded_container_uses_resting_anchor_delta_at_nonzero_origin() {
    let mut graph: Graph = Graph::new();
    let owner = graph.add_node(
        Node::container_frame(
            "frame",
            CanvasRect::new(CanvasPoint::new(100., 100.), CanvasSize::new(200., 160.)),
            (),
        )
        .with_origin((0.5, 0.5)),
    );
    let member = graph.add_node(
        card(1, 130., 140.)
            .with_container(owner)
            .with_expand_container(true),
    );
    let mut store = GraphStore::new(graph.clone());
    let mut profile = CanvasProfile::spatial_hypertext();
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    engine.set_view_layout_overrides(
        owner,
        [
            (owner, CanvasPoint::new(600., 180.)),
            (member, CanvasPoint::new(530., 140.)),
        ],
        false,
    );
    start_drag(&mut engine, &mut store, ViewPoint::new(570., 160.));
    let end = ViewPoint::new(690., 160.);
    drag_move(&mut engine, &mut store, end);
    applied(
        release(&mut engine, &mut store, end)
            .last_apply_outcome()
            .cloned()
            .unwrap(),
    );
    assert_eq!(
        store
            .node(owner)
            .unwrap()
            .sizing
            .explicit_size()
            .unwrap()
            .width,
        246.
    );
    assert_eq!(
        store.node(owner).unwrap().pos,
        graph.nodes[&owner].pos + CanvasPoint::new(23., 0.)
    );
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
}

#[test]
fn detach_zone_honors_locked_and_multi_selection_reparent_guards() {
    for locked in [false, true] {
        let mut graph: Graph = Graph::new();
        let parent = graph.add_node(card(1, 100., 100.));
        let a = graph.add_node(card(2, 300., 100.).with_branch_parent(parent, 0));
        let mut second = card(3, 300., 200.).with_branch_parent(parent, 1);
        second.draggable = Some(!locked);
        let b = graph.add_node(second);
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::mindmap();
        profile.drop.enable_detach_zone = true;
        profile.drop.single_node_reparent_only = !locked;
        let mut engine = CanvasEngine::new(profile);
        let mut selection = Selection::default();
        selection.nodes.extend([a, b]);
        engine.set_selection(&store, selection);
        start_drag(&mut engine, &mut store, ViewPoint::new(340., 120.));
        let end = ViewPoint::new(600., 400.);
        drag_move(&mut engine, &mut store, end);
        assert!(matches!(
            engine.presentation(&store).drop_preview.unwrap().intent,
            DropIntent::Canvas { .. }
        ));
        let effects = release(&mut engine, &mut store, end);
        assert!(
            !effects
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::BranchesDetached { .. }))
        );
        assert_eq!(engine.view().branch_children(Some(parent)), [a, b]);
    }
}

#[test]
fn authored_branch_reconnect_and_disconnect_are_atomic_and_cycle_safe() {
    for case in 0..4 {
        let mut graph: Graph = Graph::new();
        let parent = graph.add_node(card(1, 100., 150.));
        let other = graph.add_node(card(2, 100., 400.));
        let child = graph.add_node(
            card(3, 400., 150.).with_branch_parent(if case == 3 { other } else { parent }, 1),
        );
        graph.add_node(card(4, 700., 150.).with_branch_parent(child, 0));
        let edge =
            graph.add_edge(Edge::between_nodes(parent, child).with_kind(EdgeKind::Structural));
        let mut store = GraphStore::new(graph.clone());
        let mut profile = CanvasProfile::mindmap();
        profile.connection.empty_wire_drop = EmptyWireDropPolicy::Disconnect;
        let mut engine = CanvasEngine::new(profile);
        let mut selection = Selection::default();
        selection.edges.insert(edge);
        engine.set_selection(&store, selection);
        let plan = frame(&mut engine, &store, VIEWPORT);
        assert_eq!(plan.reconnect_knobs().len(), if case == 3 { 2 } else { 1 });
        let knob = plan
            .reconnect_knobs()
            .iter()
            .find(|k| k.endpoint == EdgeEndpoint::Source)
            .unwrap();
        start_drag(&mut engine, &mut store, knob.screen_pos);
        let end = match case {
            0 => ViewPoint::new(140., 420.),
            1 => ViewPoint::new(740., 170.),
            _ => ViewPoint::new(300., 350.),
        };
        drag_move(&mut engine, &mut store, end);
        if case == 1 {
            assert!(matches!(
                engine
                    .presentation(&store)
                    .connection_preview
                    .unwrap()
                    .target,
                Some((
                    _,
                    ConnectionDecision::Rejected(ConnectionRejection::CycleDetected)
                ))
            ));
        }
        let effects = release(&mut engine, &mut store, end);
        if case == 1 {
            assert!(matches!(
                effects.last_apply_outcome().cloned(),
                Some(ApplyOutcome::Rejected(_))
            ));
            assert_eq!(store.graph(), &graph);
            assert!(!store.can_undo());
            continue;
        }
        applied(effects.last_apply_outcome().cloned().unwrap());
        assert_eq!(
            effects
                .events
                .iter()
                .any(|e| matches!(e,CanvasEvent::BranchesDetached{nodes} if nodes==&[child])),
            case == 2
        );
        assert_eq!(
            store.node(child).unwrap().branch_parent,
            (case != 2).then_some(other)
        );
        assert_eq!(
            store.edge(edge).map(|e| (e.source, e.target)),
            (case == 0).then_some((other, child))
        );
        let after = store.graph().clone();
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        assert!(store.redo());
        assert_eq!(store.graph(), &after);
    }
}

#[test]
fn fork_spine_cut_ignores_shared_runs_and_only_hits_one_exclusive_leg() {
    for mode in [
        BranchLayoutMode::Right,
        BranchLayoutMode::Left,
        BranchLayoutMode::TopDown,
        BranchLayoutMode::BottomUp,
    ] {
        let vertical = matches!(mode, BranchLayoutMode::TopDown | BranchLayoutMode::BottomUp);
        let sign = if matches!(mode, BranchLayoutMode::Left | BranchLayoutMode::BottomUp) {
            -1.
        } else {
            1.
        };
        let at = |growth: f32, lateral: f32| {
            if vertical {
                ViewPoint::new(400. + lateral, 350. + sign * growth)
            } else {
                ViewPoint::new(400. + sign * growth, 350. + lateral)
            }
        };
        for offsets in [[100., 200.], [-100., 100.], [-200., -100.]] {
            let mut graph: Graph = Graph::new();
            let root = graph.add_node(card(1, 360., 330.).with_branch_layout(mode));
            let mut children = Vec::new();
            for (i, &offset) in offsets.iter().enumerate() {
                let p = at(220., offset);
                children.push(graph.add_node(
                    card(2 + i as u64, p.x - 40., p.y - 20.).with_branch_parent(root, i as i64),
                ));
            }
            let mut store = GraphStore::new(graph);
            let mut engine = CanvasEngine::new(
                CanvasProfile::mindmap()
                    .with_derived_structural_connectors(EdgeRoute::fork_spine()),
            );
            let plan = frame(&mut engine, &store, VIEWPORT);
            assert_eq!(
                plan.edge_plan
                    .shared_trunks
                    .iter()
                    .map(|t| plan.edge_plan.trunk_commands(t).unwrap().len() / 2)
                    .sum::<usize>(),
                if offsets[0] * offsets[1] > 0. { 2 } else { 3 }
            );
            let axis = if vertical { 48. } else { 68. };
            let cross = offsets[0].signum() * 50.;
            assert_eq!(
                plan.hit_plan.pick(engine.view(), &store, at(axis, cross)),
                HitTarget::Background
            );
            engine.set_tool_mode(ToolMode::Cut);
            start_drag(&mut engine, &mut store, at(axis - 18., cross));
            let effect = release(&mut engine, &mut store, at(axis + 18., cross));
            assert!(
                !effect
                    .events
                    .iter()
                    .any(|e| matches!(e, CanvasEvent::BranchesDetached { .. }))
            );
            assert!(!store.can_undo());
            start_drag(&mut engine, &mut store, at(130., offsets[0] - 20.));
            let effect = release(&mut engine, &mut store, at(130., offsets[0] + 20.));
            assert!(effect.events.iter().any(
                |e| matches!(e,CanvasEvent::BranchesDetached{nodes} if nodes==&children[..1])
            ));
            assert_eq!(engine.view().branch_children(Some(root)), &children[1..]);
        }
    }
}

#[test]
fn explicit_fork_offsets_have_distinct_paint_bounds_but_exclusive_hits() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 100., 100.));
    for (i, offset) in [50., 90., 90.].into_iter().enumerate() {
        let child = graph.add_node(card(i as u64 + 2, 600., 200. + i as f32 * 80.));
        graph.add_edge(
            Edge::with_anchors(
                root,
                EdgeAnchor::NodeSide {
                    side: HandlePosition::Right,
                    ratio: 0.5,
                },
                child,
                EdgeAnchor::NodeSide {
                    side: HandlePosition::Left,
                    ratio: 0.5,
                },
                (),
            )
            .with_route(EdgeRoute::ForkSpine {
                spine_offset: offset,
                border_radius: 0.,
            }),
        );
    }
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
    let plan = frame(&mut engine, &store, VIEWPORT);
    assert_eq!(
        plan.edge_plan
            .shared_trunks
            .iter()
            .filter(|s|matches!(plan.edge_plan.trunk_commands(s).unwrap(),[jellyflow::PathCommand::MoveTo(a),jellyflow::PathCommand::LineTo(b),..] if a.y==b.y))
            .count(),
        2
    );
    for item in plan.edge_plan.resting_edges {
        let route = engine
            .view()
            .edge_route(item.authored_edge().unwrap())
            .unwrap();
        assert!(route.bounds.contains_point(route.endpoints.source.point));
        assert!(route.flattened.segments.iter().all(|s| s.from.y == s.to.y));
    }
    assert_eq!(
        plan.hit_plan
            .pick(engine.view(), &store, ViewPoint::new(230., 170.)),
        HitTarget::Background
    );
}

#[test]
fn hysteresis_retains_child_and_sibling_symmetrically_at_two_zooms() {
    let mut graph: Graph = Graph::new();
    graph.add_node(card(1, 200., 200.));
    let mut store = GraphStore::new(graph);
    for zoom in [1., 2.] {
        let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
        engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), zoom).unwrap());
        for sign in [1., -1.] {
            let point = |offset: f32| ViewPoint::new(260. * zoom, 209.6 * zoom + offset * sign);
            engine.dispatch(&mut store, external(point(2.)), input_context());
            for (offset, held) in [(-2., true), (-5., true), (-7., false)] {
                engine.dispatch(
                    &mut store,
                    CanvasInput::ExternalDrag(ExternalDragInput::Move(pointer(point(offset)))),
                    input_context(),
                );
                let intent = engine.presentation(&store).drop_preview.unwrap().intent;
                assert!(matches!(
                    intent,
                    DropIntent::AsChild { .. } | DropIntent::InsertSibling { .. }
                ));
                assert_eq!(
                    matches!(intent, DropIntent::AsChild { .. }),
                    held == (sign > 0.),
                    "zoom {zoom} offset {offset}"
                );
            }
        }
    }
}

#[test]
fn programmatic_probe_changes_invalidate_stationary_slots_before_mount() {
    for case in 0..4 {
        let mut graph: Graph = Graph::new();
        let root = graph.add_node(card(1, 100., 100.));
        let id = graph.add_node(card(2, 400., 300.).with_branch_parent(root, 0));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
        let point = ViewPoint::new(465., 320.);
        engine.dispatch_with_handlers(
            &mut store,
            external(point),
            input_context(),
            |_, _, _, _| Some([(id, CanvasPoint::new(610., 500.))].into_iter().collect()),
            |_, _, _| unreachable!(),
        );
        assert_eq!(
            engine
                .presentation(&store)
                .drop_preview
                .unwrap()
                .target_node,
            Some(id)
        );
        assert!(engine.needs_tick());
        match case {
            0 => {
                engine
                    .set_viewport(ViewportTransform::new(CanvasPoint::new(0., 120.), 1.).unwrap());
            }
            1 => {
                engine.set_view_collapsed(&store, root, Some(true));
            }
            _ => {
                engine.set_view_layout_overrides(
                    root,
                    [(
                        id,
                        if case == 2 {
                            CanvasPoint::new(550., 500.)
                        } else {
                            CanvasPoint::new(405., 300.)
                        },
                    )],
                    false,
                );
            }
        }
        let plan = frame(&mut engine, &store, VIEWPORT);
        let preview = plan.presentation.drop_preview.unwrap();
        if case == 3 {
            // Even when the slot identity survives, the previous ghost used stale geometry.
            assert_eq!(preview.target_node, Some(id));
        } else {
            assert!(matches!(preview.intent, DropIntent::Canvas { .. }));
        }
        assert!(engine.view().drag_preview_overrides().is_empty());
        for _ in 0..20 {
            tick(&mut engine, &mut store, 0.05);
        }
        assert!(engine.view().drag_preview_overrides().is_empty());
        assert!(!engine.needs_tick());
    }
}

#[test]
fn native_and_registered_overlays_block_internal_and_external_drops() {
    for internal in [false, true] {
        for registered in [false, true] {
            let mut graph: Graph = Graph::new();
            let id = graph.add_node(card(1, 100., 100.));
            graph.add_node(card(2, 400., 300.));
            let mut store = GraphStore::new(graph);
            let mut engine = CanvasEngine::new(CanvasProfile::mindmap());
            let point = ViewPoint::new(465., 320.);
            let input = if internal {
                start_drag(&mut engine, &mut store, ViewPoint::new(140., 120.));
                CanvasInput::PointerMove(pointer(point))
            } else {
                engine.dispatch(&mut store, external(point), input_context());
                CanvasInput::ExternalDrag(ExternalDragInput::Move(pointer(point)))
            };
            let mut ctx = input_context();
            let overlay = OverlayId::new(1);
            if registered {
                engine.register_overlay(
                    overlay,
                    ViewRect::new(ViewPoint::new(420., 300.), ViewSize::new(80., 50.)),
                    None,
                );
            } else {
                ctx.over_overlay = Some(overlay);
            }
            engine.dispatch(&mut store, input, ctx);
            assert!(engine.presentation(&store).drop_preview.is_none());
            tick(&mut engine, &mut store, 0.1);
            assert!(engine.presentation(&store).drop_preview.is_none());
            let up = if internal {
                CanvasInput::PointerUp(pointer(point))
            } else {
                CanvasInput::ExternalDrag(ExternalDragInput::Drop(pointer(point)))
            };
            let effects = engine.dispatch_with_drop_handler(&mut store, up, ctx, |_, _, _| {
                panic!("occluded drop reached handler")
            });
            assert!(
                !effects
                    .events
                    .iter()
                    .any(|e| matches!(e, CanvasEvent::DropRequested { .. }))
            );
            assert_eq!(store.node(id).unwrap().branch_parent, None);
        }
    }
}

#[test]
fn custom_emphasis_select_all_and_minimap_use_visible_projected_branches() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(1, 100., 150.));
    let child = graph.add_node(
        card(2, 400., 150.)
            .with_branch_parent(root, 1)
            .with_collapsed(true),
    );
    graph.add_node(card(3, 700., 150.).with_branch_parent(child, 1));
    let other = graph.add_node(card(4, 100., 400.));
    let authored = graph.add_edge(Edge::reference(child, other));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    for explicit in [true, false] {
        engine.set_emphasis_mode(EmphasisMode::custom(
            [root, child],
            explicit.then_some(authored),
        ));
        let plan = frame(&mut engine, &store, VIEWPORT);
        let item = plan
            .edge_plan
            .resting_edges
            .iter()
            .chain(&plan.edge_plan.elevated_edges)
            .find(|i| i.is_derived_structural())
            .unwrap();
        assert_eq!(
            item.emphasis,
            if explicit {
                NodeEmphasis::Dimmed
            } else {
                NodeEmphasis::Highlighted
            }
        );
    }
    key(
        &mut engine,
        &mut store,
        LogicalKey::Char('a'),
        ModifiersState::new(false, false, false, false, true),
    );
    assert_eq!(
        engine.view().selection().structural_branches,
        [child].into_iter().collect()
    );
    let plan = frame(&mut engine, &store, VIEWPORT);
    let knob = plan.branch_reconnect_knobs()[0].1;
    start_drag(&mut engine, &mut store, knob);
    drag_move(&mut engine, &mut store, ViewPoint::new(300., 380.));
    let live = frame(&mut engine, &store, VIEWPORT);
    assert!(live.presentation.branch_reconnect.is_some());
    for (frame, count) in [(&plan, 2), (&live, 1)] {
        let mini = build_minimap_scene(
            &store,
            engine.view(),
            &frame.presentation,
            VIEWPORT,
            frame.minimap_projection.unwrap(),
            MiniMapOptions::with_edges(true),
        );
        assert_eq!(mini.edges.len(), count);
    }
}

#[test]
fn synthetic_cycle_root_context_does_not_drift_when_rebuilding() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100., 150.));
    let b = graph.add_node(
        card(2, 400., 150.)
            .with_branch_parent(a, 0)
            .with_branch_layout(BranchLayoutMode::TopDown),
    );
    graph.nodes.get_mut(&a).unwrap().branch_parent = Some(b);
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    for _ in 0..4 {
        let plan = frame(&mut engine, &graph, VIEWPORT);
        let edge = plan
            .edge_plan
            .resting_edges
            .iter()
            .find(|e| e.target == b)
            .unwrap();
        assert_eq!((edge.branch_depth, edge.root_branch), (1, Some(b)));
        assert_eq!(
            engine
                .view()
                .structural_route(b)
                .unwrap()
                .endpoints
                .source
                .position,
            HandlePosition::Right
        );
        engine.set_view_collapsed(&graph, b, Some(true));
        engine.set_view_collapsed(&graph, b, Some(false));
    }
}

#[test]
fn derived_branch_selection_obeys_graph_policy_across_input_modes() {
    for selectable in [false, true] {
        let mut graph: Graph = Graph::new();
        let root = graph.add_node(card(1, 100., 180.));
        let child = graph.add_node(card(2, 500., 180.).with_branch_parent(root, 0));
        let mut store =
            GraphStore::new(graph).with_policy(GraphPolicy::default().with_selectable(selectable));
        let profile =
            CanvasProfile::workflow().with_derived_structural_connectors(EdgeRoute::Straight);
        let mut e = CanvasEngine::new(profile);
        let midpoint = ViewPoint::new(340., 200.);
        assert_eq!(
            frame(&mut e, &store, VIEWPORT)
                .hit_plan
                .pick(e.view(), &store, midpoint),
            HitTarget::StructuralBranch(child)
        );
        press(&mut e, &mut store, midpoint);
        release(&mut e, &mut store, midpoint);
        let check = |e: &CanvasEngine| {
            assert_eq!(
                e.view().selection().structural_branches.contains(&child),
                selectable
            )
        };
        check(&e);
        for tool in [ToolMode::Select, ToolMode::Lasso] {
            let mut e = CanvasEngine::new(profile);
            e.set_tool_mode(tool);
            frame(&mut e, &store, VIEWPORT);
            let start = ViewPoint::new(270., 140.);
            press(&mut e, &mut store, start);
            for (x, y) in [(420., 140.), (420., 260.), (270., 260.)] {
                e.dispatch(
                    &mut store,
                    CanvasInput::PointerMove(pointer(ViewPoint::new(x, y))),
                    input_context(),
                );
            }
            release(
                &mut e,
                &mut store,
                if tool == ToolMode::Lasso {
                    start
                } else {
                    ViewPoint::new(420., 260.)
                },
            );
            check(&e);
        }
        let mut e = CanvasEngine::new(profile);
        frame(&mut e, &store, VIEWPORT);
        key(
            &mut e,
            &mut store,
            LogicalKey::Char('a'),
            ModifiersState::new(false, false, false, false, true),
        );
        check(&e);
    }
}
