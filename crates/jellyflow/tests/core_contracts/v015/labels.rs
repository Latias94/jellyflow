use super::*;

fn labeled_store() -> (GraphStore, EdgeId) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100.0, 200.0));
    let b = graph.add_node(card(2, 600.0, 200.0));
    let edge = graph.add_edge(
        Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Right),
            b,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(EdgeRoute::Straight)
        .with_label("primary")
        .with_extra_label(
            EdgeLabel::new("extra").with_placement(EdgeLabelPlacement::along_path(0.25)),
        ),
    );
    (GraphStore::new(graph), edge)
}

#[test]
fn auto_label_stagger_uses_the_same_direction_for_opposite_edges() {
    let (mut store, forward) = labeled_store();
    let edge = store.edge(forward).unwrap();
    let mut graph = store.graph().clone();
    let reverse = graph.add_edge(
        Edge::with_anchors(
            edge.target,
            edge.target_anchor,
            edge.source,
            edge.source_anchor,
            (),
        )
        .with_route(EdgeRoute::Straight)
        .with_label("reverse"),
    );
    store.replace_graph(graph).unwrap();
    let mut profile = CanvasProfile::default();
    profile.scene.parallel_edge_spacing = 0.0;
    let mut engine = CanvasEngine::new(profile);
    let plan = frame(&mut engine, &store);
    let pos = |edge| {
        plan.edge_labels()
            .iter()
            .find(|l| l.edge == edge && l.label_index == 0)
            .unwrap()
            .canvas_pos
            .x
    };
    let mut x = [pos(forward), pos(reverse)];
    x.sort_by(f32::total_cmp);
    close(x[0], 200.0 + 400.0 * 0.42);
    close(x[1], 200.0 + 400.0 * 0.58);
    engine.set_derived_edge_routes(
        &store,
        [DerivedEdgeRoute::new(reverse, vec![]).with_label_center(Some(point(425.0, 270.0)))],
    );
    let plan = frame(&mut engine, &store);
    assert_eq!(
        plan.edge_labels()
            .iter()
            .find(|l| l.edge == reverse)
            .unwrap()
            .canvas_pos,
        point(425.0, 270.0)
    );
}

#[test]
fn batch_label_placement_clamps_before_collision_and_prioritizes_pinned_labels() {
    let viewport = screen_rect(50.0, 30.0, 220.0, 160.0);
    let size = ViewSize::new(100.0, 20.0);
    let above = ViewPoint::new(120.0, 10.0);
    let pinned = EdgeLabelCandidate::new(above, size).with_pinned(true);
    let auto = EdgeLabelCandidate::new(above, size)
        .with_bend_handle(Some((ViewPoint::new(120.0, 82.0), 8.0)));
    let obstacle = screen_rect(75.0, 58.0, 85.0, 10.0);
    let results = resolve_edge_label_rects(viewport, &[auto, pinned, auto], &[obstacle]);
    let [first, fixed, second] = results.try_into().unwrap();
    let (first, fixed, second) = (first.unwrap(), fixed.unwrap(), second.unwrap());
    close(fixed.top(), 34.0);
    assert!(first.top() >= 90.0);
    assert!(second.top() >= first.bottom() + 4.0);
    for placed in [first, second] {
        assert!(placed.bottom() <= viewport.bottom() - 4.0);
        assert!(!placed.intersects(obstacle) && !placed.intersects(fixed));
    }
    let single = resolve_edge_label_rect(above, size, viewport, None, &[fixed]).unwrap();
    assert_eq!(single.top(), fixed.bottom() + 4.0);
}

#[test]
fn wide_labels_are_available_for_measurement_even_when_the_wire_is_outside_the_view() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, -180.0, 100.0));
    let b = graph.add_node(card(2, -180.0, 370.0));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::Straight)
            .with_label("Wide label near the left edge"),
    );
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let plan = frame(&mut engine, &store);
    let item = plan
        .edge_labels()
        .iter()
        .find(|label| label.edge == edge)
        .unwrap();
    assert!(item.screen_pos.x < -50.0 && item.screen_pos.x > -160.0);
    assert!(plan.edge_plan.resting_edges.is_empty());
}

#[test]
fn label_hits_use_visible_pills_first_then_distance_then_draw_order() {
    let (mut store, a) = labeled_store();
    let original = store.edge(a).unwrap();
    let mut graph = store.graph().clone();
    let b = graph
        .add_edge(Edge::between_nodes(original.target, original.source).with_label("second edge"));
    store.replace_graph(graph).unwrap();
    let mut engine = CanvasEngine::default();
    let mut plan = frame(&mut engine, &store);
    let left = screen_rect(300.0, 100.0, 20.0, 12.0);
    let right = screen_rect(340.0, 100.0, 20.0, 12.0);
    let min = ViewSize::new(100.0, 40.0);
    let mut hits = FrameHits::default();
    hits.push_label_with_min_hit(a, 1, Some(left), min);
    hits.push_label_with_min_hit(b, 0, Some(right), min);
    assert!(engine.publish_frame_hits(&mut plan, hits.clone()));
    let pick = |plan: &FramePlan, x, y| {
        plan.hit_plan
            .pick_detail(engine.view(), &store, ViewPoint::new(x, y))
    };
    let a_part = CanvasPart::EdgeLabel { edge: a, slot: 1 };
    let b_part = CanvasPart::EdgeLabel { edge: b, slot: 0 };
    let visual = pick(&plan, 311.0, 106.0);
    assert_eq!(visual.part, a_part);
    assert_eq!(visual.part.precise_target(), HitTarget::EdgeLabel(a, 1));
    assert_eq!(visual.bounds, Some(left));
    assert_eq!(pick(&plan, 324.0, 106.0).part, a_part);
    assert_eq!(pick(&plan, 330.0, 106.0).part, b_part);
    hits.push_label_with_min_hit(b, 0, Some(left), min);
    assert!(engine.publish_frame_hits(&mut plan, hits));
    assert_eq!(
        plan.hit_plan
            .pick_detail(engine.view(), &store, left.center().unwrap())
            .part,
        b_part
    );
}

#[test]
fn edge_label_drag_projects_snaps_and_commits_primary_and_extra_slots() {
    for (slot, alt) in [(0, false), (1, true)] {
        let (mut store, edge) = labeled_store();
        let before = store.graph().clone();
        let mut engine = CanvasEngine::default();
        let mut plan = frame(&mut engine, &store);
        let at = plan
            .edge_labels()
            .iter()
            .find(|label| label.label_index == slot)
            .unwrap()
            .screen_pos;
        let mut hits = FrameHits::default();
        hits.push_label(
            edge,
            slot,
            Some(screen_rect(at.x - 20.0, at.y - 10.0, 40.0, 20.0)),
        );
        assert!(engine.publish_frame_hits(&mut plan, hits));
        let down = pointer(at.x, at.y, 1.0);
        let mut up = pointer(500.0, 238.0, 1.1);
        up.modifiers.alt = alt;
        send(&mut engine, &mut store, CanvasInput::PointerDown(down));
        assert!(engine.presentation(&store).dragging_edge_label.is_none());
        send(&mut engine, &mut store, CanvasInput::PointerMove(up));
        let preview = engine.presentation(&store).dragging_edge_label.unwrap();
        let offset = if alt { 8.0 } else { 0.0 };
        let expected = EdgeLabelPlacement::along_path(0.75).with_normal_offset(offset);
        assert_eq!(
            (preview.edge, preview.label_index, preview.placement),
            (edge, slot, expected)
        );
        assert_eq!(preview.canvas_pos, point(500.0, 230.0 + offset));
        let live = frame(&mut engine, &store);
        assert_eq!(
            live.edge_labels()
                .iter()
                .find(|label| label.label_index == slot)
                .unwrap()
                .canvas_pos,
            preview.canvas_pos
        );
        assert_eq!(store.graph(), &before);
        let effects = send(&mut engine, &mut store, CanvasInput::PointerUp(up));
        assert!(matches!(
            effects.last_apply_outcome().cloned(),
            Some(ApplyOutcome::Applied(_))
        ));
        assert!(
            !effects
                .events
                .iter()
                .any(|event| matches!(event, CanvasEvent::EdgeLabelClicked { .. }))
        );
        assert_eq!(
            store.edge(edge).unwrap().label_at(slot).unwrap().1,
            expected
        );
        let other = if slot == 0 { 1 } else { 0 };
        assert_eq!(
            store.edge(edge).unwrap().label_at(other),
            before.edge(edge).unwrap().label_at(other)
        );
        assert!(store.undo());
        assert_eq!(store.graph(), &before);
    }
}

#[test]
fn edge_label_clicks_and_double_clicks_do_not_edit_placement() {
    for dragging in [true, false] {
        let (mut store, edge) = labeled_store();
        let mut profile = CanvasProfile::default();
        profile.scene.draggable_edge_labels = dragging;
        let mut engine = CanvasEngine::new(profile);
        let revisions = store.revisions();
        for (time, double) in [(1.0, false), (1.15, true)] {
            let mut plan = frame(&mut engine, &store);
            let hit = screen_rect(274.0, 210.0, 52.0, 20.0);
            let mut hits = FrameHits::default();
            hits.push_label(edge, 1, Some(hit));
            assert!(engine.publish_frame_hits(&mut plan, hits));
            let down = pointer(300.0, 220.0, time);
            send(&mut engine, &mut store, CanvasInput::PointerDown(down));
            let up = send(&mut engine, &mut store, CanvasInput::PointerUp(down));
            assert!(up.events.iter().any(|event| matches!(event, CanvasEvent::EdgeLabelClicked { edge: id, label_index: 1, .. } if *id == edge)));
            assert_eq!(up.events.iter().any(|event| matches!(event, CanvasEvent::EdgeLabelDoubleClicked { edge: id, label_index: 1, .. } if *id == edge)), double);
        }
        assert_eq!(store.revisions(), revisions);
    }
}

#[test]
fn label_drag_requires_scene_and_graph_permission() {
    for (scene, policy) in [
        (false, GraphPolicy::default()),
        (true, GraphPolicy::default().with_label_draggable(false)),
        (true, GraphPolicy::read_only()),
    ] {
        let (mut store, edge) = labeled_store();
        store.set_policy(policy);
        let mut profile = CanvasProfile::default();
        profile.scene.draggable_edge_labels = scene;
        let mut engine = CanvasEngine::new(profile);
        let mut plan = frame(&mut engine, &store);
        let mut hits = FrameHits::default();
        hits.push_label(edge, 0, Some(screen_rect(380.0, 220.0, 40.0, 20.0)));
        assert!(engine.publish_frame_hits(&mut plan, hits));
        let down = pointer(400.0, 230.0, 1.0);
        let end = pointer(480.0, 260.0, 1.1);
        send(&mut engine, &mut store, CanvasInput::PointerDown(down));
        send(&mut engine, &mut store, CanvasInput::PointerMove(end));
        assert!(engine.presentation(&store).dragging_edge_label.is_none());
        send(&mut engine, &mut store, CanvasInput::PointerUp(end));
        assert_eq!(
            store.edge(edge).unwrap().label_placement,
            EdgeLabelPlacement::Auto
        );
    }
}

#[test]
fn selection_and_bend_handle_setters_expire_native_drop_label_geometry() {
    let (store, edge) = labeled_store();
    let mut profile = CanvasProfile::default();
    profile.drop.edge_drop_mode = EdgeDropMode::AttachOnLabelSpliceOnWire;
    let mut engine = CanvasEngine::new(profile);
    let at = point(400.0, 105.0);
    let probe = |engine: &CanvasEngine| {
        evaluate_drop_zone(
            &store,
            engine.view(),
            at,
            DragSubject::External("payload"),
            &Default::default(),
            &Default::default(),
            profile.drop,
            ModifiersState::default(),
            1.0,
        )
        .intent
    };
    for change_selection in [true, false] {
        let mut plan = frame(&mut engine, &store);
        let mut hits = FrameHits::default();
        hits.push_label(edge, 0, Some(screen_rect(370.0, 95.0, 60.0, 20.0)));
        assert!(engine.publish_frame_hits(&mut plan, hits));
        engine.set_selection(&store, engine.view().selection().clone());
        assert!(matches!(
            probe(&engine),
            DropIntent::AttachToEdge {
                label_slot: Some(0),
                ..
            }
        ));
        if change_selection {
            let mut selection = Selection::default();
            selection.edges.insert(edge);
            engine.set_selection(&store, selection);
        } else {
            assert!(engine.set_show_bend_handles(false));
        }
        assert!(matches!(probe(&engine), DropIntent::Canvas { .. }));
    }
}
