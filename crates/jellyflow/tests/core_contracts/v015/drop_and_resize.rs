use super::*;

fn narrow_badge_profile() -> CanvasProfile {
    let mut profile = CanvasProfile::default();
    profile.camera.safe_insets = ViewInsets::new(0.0, 500.0, 0.0, 160.0);
    profile.drop.orientation = BranchLayoutMode::Right;
    profile.drop.external_child_zone = Some(ChildDropZoneMode::ExternalSideBadge {
        width_px: 80.0,
        height_px: 26.0,
        gap_px: 10.0,
    });
    profile.drop.enable_sibling_reorder = false;
    profile
}

#[test]
fn narrow_safe_pane_uses_the_same_clamped_badge_for_arming_hits_and_hysteresis() {
    let mut graph: Graph = Graph::new();
    let container = graph.add_node(Node::container_frame(
        "frame",
        rect(160.0, 80.0, 140.0, 250.0),
        (),
    ));
    let parent = graph.add_node(card(1, 180.0, 150.0).with_container(container));
    let mut store = GraphStore::new(graph);
    let mut profile = narrow_badge_profile();
    profile.drop.merge_mode = DropMergeMode::AltOnly;
    let mut engine = CanvasEngine::new(profile);
    let data = "host payload";
    send(
        &mut engine,
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            sample: pointer(195.0, 180.0, 1.0),
            payload_id: data.into(),
        }),
    );
    let armed = engine.presentation(&store).drop_preview.unwrap();
    assert_eq!(armed.intent, DropIntent::InsideContainer { container });
    let armed = armed.side_badges_iter().next().unwrap();
    let expected = rect(216.0, 167.0, 80.0, 26.0);
    assert_eq!(armed.rect, expected);
    assert_eq!(armed.side, BranchSide::Right);
    assert!(!armed.active);

    let mut inside = pointer(250.0, 180.0, 1.1);
    let input = |sample| CanvasInput::ExternalDrag(ExternalDragInput::Move(sample));
    send(&mut engine, &mut store, input(inside));
    let active = engine.presentation(&store).drop_preview.unwrap();
    assert_eq!(
        active.intent,
        DropIntent::AsChild {
            parent,
            side: BranchSide::Right
        }
    );
    assert_eq!(active.badge_rect, Some(expected));
    assert_eq!(active.side_badges_iter().next().unwrap().rect, expected);
    send(&mut engine, &mut store, input(pointer(214.0, 180.0, 1.2)));
    let held = engine.presentation(&store).drop_preview.unwrap();
    assert_eq!(held.intent, active.intent);
    assert_eq!(held.badge_rect, Some(expected));

    inside.modifiers.alt = true;
    send(&mut engine, &mut store, input(inside));
    let merged = engine.presentation(&store).drop_preview.unwrap();
    assert_eq!(merged.intent, DropIntent::MergeInto { target: parent });
    assert!(merged.badge_rect.is_none());
    assert_eq!(merged.side_badges_iter().count(), 0);
}

#[test]
fn changing_safe_insets_reclamps_a_stationary_drop_badge_on_the_next_frame() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 180.0, 150.0));
    let mut store = GraphStore::new(graph);
    let mut profile = narrow_badge_profile();
    profile.drop.merge_mode = DropMergeMode::AltOnly;
    let mut engine = CanvasEngine::new(profile);
    send(
        &mut engine,
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Enter {
            sample: pointer(195.0, 180.0, 1.0),
            payload_id: "fixture".into(),
        }),
    );
    send(
        &mut engine,
        &mut store,
        CanvasInput::ExternalDrag(ExternalDragInput::Move(pointer(250.0, 180.0, 1.1))),
    );
    let before = engine.presentation(&store).drop_preview.unwrap();
    assert_eq!(
        before.intent,
        DropIntent::AsChild {
            parent,
            side: BranchSide::Right
        }
    );
    assert_eq!(before.badge_rect, Some(rect(216.0, 167.0, 80.0, 26.0)));

    let mut style = DropPreviewStyle::default();
    for show in [true, false, true] {
        style.show_badges = show;
        engine.sync_drop_preview_style(&style);
        let f = frame(&mut engine, &store);
        for plan in [&f.hit_plan, engine.hit_plan().unwrap()] {
            let hit = plan.pick(engine.view(), &store, ViewPoint::new(250., 180.));
            assert_eq!(
                matches!(hit, HitTarget::DropBadge(id,_) if id == parent),
                show
            );
        }
    }
    assert!(engine.set_safe_insets(ViewInsets::new(0.0, 520.0, 0.0, 160.0)));
    let after = frame(&mut engine, &store)
        .presentation
        .drop_preview
        .unwrap();
    assert_eq!(after.intent, before.intent);
    assert_eq!(after.badge_rect, Some(rect(196.0, 167.0, 80.0, 26.0)));
    assert_eq!(
        after.side_badges_iter().next().unwrap().rect,
        after.badge_rect.unwrap()
    );
}

#[test]
fn clip_keeps_badge_geometry_and_remote_cards_do_not_become_boundary_targets() {
    let mut graph: Graph = Graph::new();
    graph.add_node(card(1, 180.0, 150.0));
    graph.add_node(card(2, 540.0, 150.0));
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let mut policy = narrow_badge_profile().drop;
    let excluded = Default::default();
    let safe = rect(160.0, 0.0, 140.0, 600.0);
    let evaluate = |at, policy| {
        evaluate_drop_zone_in_viewport(
            &graph,
            &view,
            at,
            DragSubject::External("fixture"),
            &excluded,
            &excluded,
            policy,
            ModifiersState::default(),
            1.0,
            Some(safe),
        )
    };
    let remote = evaluate(point(585.0, 180.0), policy)
        .side_badges_iter()
        .next()
        .unwrap();
    assert_eq!(remote.rect, rect(650.0, 167.0, 80.0, 26.0));
    policy.side_badge_overflow = SideBadgeOverflowPolicy::Clip;
    let clipped = evaluate(point(195.0, 180.0), policy);
    assert_eq!(
        clipped.side_badges_iter().next().unwrap().rect,
        rect(290.0, 167.0, 80.0, 26.0)
    );
    assert_eq!(
        clipped,
        evaluate_drop_zone(
            &graph,
            &view,
            point(195.0, 180.0),
            DragSubject::External("fixture"),
            &excluded,
            &excluded,
            policy,
            ModifiersState::default(),
            1.0
        )
    );
}

#[test]
fn auto_pan_uses_independent_bands_and_cancels_camera_flight_before_advancing() {
    for horizontal in [false, true] {
        let mut profile = CanvasProfile::default();
        profile.gestures.auto_pan_band_px = 80.0;
        profile.gestures.auto_pan_speed_px_per_sec = 400.0;
        let mut engine = CanvasEngine::new(profile);
        let mut store = GraphStore::new(Graph::new());
        let (mut sample, expected) = if horizontal {
            (pointer(60.0, 20.0, 1.0), point(2.5, 0.0))
        } else {
            (pointer(20.0, 60.0, 1.0), point(0.0, 2.5))
        };
        sample.viewport_size = if horizontal {
            ViewSize::new(800.0, 40.0)
        } else {
            ViewSize::new(40.0, 600.0)
        };
        send(
            &mut engine,
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                sample,
                payload_id: "example".into(),
            }),
        );
        assert!(engine.needs_tick());
        let target = ViewportTransform::new(point(-100.0, -120.0), 2.0).unwrap();
        engine.animate_viewport_to(target, ViewportTransition::SMOOTH);
        assert_eq!(engine.viewport_destination(), target);
        send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.05 });
        let tick = send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.05 });
        assert_eq!(engine.viewport().pan, expected);
        assert_eq!(engine.viewport().zoom, 1.0);
        assert_eq!(engine.viewport_destination(), engine.viewport());
        assert_eq!(
            tick.events
                .iter()
                .filter_map(|e| {
                    if let CanvasEvent::ViewportChanged { origin, .. } = e {
                        Some(*origin)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>(),
            [ChangeOrigin::User]
        );
        send(
            &mut engine,
            &mut store,
            CanvasInput::ExternalDrag(ExternalDragInput::Cancel),
        );
        assert!(!engine.needs_tick());
    }
}

fn select(engine: &mut CanvasEngine, store: &GraphStore, nodes: impl IntoIterator<Item = NodeId>) {
    let mut selection = Selection::default();
    selection.nodes.extend(nodes);
    engine.set_selection(store, selection);
}

fn group_handle(plan: &FramePlan, handle: ResizeHandle) -> ViewPoint {
    plan.group_resize_handles()
        .iter()
        .find(|item| item.handle == handle)
        .unwrap()
        .screen_pos
}

#[test]
fn group_resize_previews_cards_routes_and_collapsed_members_and_has_one_undo() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        card(1, 150.0, 130.0)
            .with_origin((0.5, 0.5))
            .with_resizable(true),
    );
    let b = graph.add_node(card(2, 360.0, 160.0).with_resizable(true));
    let container = graph.add_node(
        card(3, 240.0, 240.0)
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    let mut hidden = card(4, 250.0, 258.0).with_container(container);
    hidden.draggable = Some(false);
    let hidden = graph.add_node(hidden);
    let fixed = graph.add_node(card(5, 240.0, 160.0).with_resizable(false));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph.clone());
    let mut profile = CanvasProfile::workflow();
    profile.gestures.alignment_snap_px = None;
    profile.gestures.min_node_size = CanvasSize::new(20.0, 20.0);
    let mut engine = CanvasEngine::new(profile);
    select(&mut engine, &store, [a, b, container, fixed, hidden]);
    let initial = frame(&mut engine, &store);
    let bounds = initial.group_resize_bounds.unwrap();
    assert_eq!(bounds, screen_rect(100.0, 100.0, 360.0, 184.0));
    assert_eq!(initial.group_resize_handles().len(), 4);
    let at = group_handle(&initial, ResizeHandle::BottomRight);
    assert_eq!(
        initial.hit_plan.pick(engine.view(), &store, at),
        HitTarget::GroupResize(ResizeHandle::BottomRight)
    );
    let original_path = engine.view().edge_route(edge).unwrap().path.clone();
    let down = pointer(at.x, at.y, 1.0);
    let mut end = pointer(
        at.x + bounds.size.width * 0.5,
        at.y + bounds.size.height * 0.5,
        1.1,
    );
    end.modifiers.shift = true;
    send(&mut engine, &mut store, CanvasInput::PointerDown(down));
    assert!(engine.presentation(&store).group_resize.is_none());
    send(&mut engine, &mut store, CanvasInput::PointerMove(end));
    let presentation = engine.presentation(&store);
    let preview = presentation.group_resize.as_ref().unwrap();
    assert_eq!(preview.bounds, rect(100.0, 100.0, 540.0, 276.0));
    assert_eq!(preview.nodes[&a], rect(100.0, 100.0, 150.0, 90.0));
    assert_eq!(preview.nodes[&b], rect(490.0, 190.0, 150.0, 90.0));
    assert_eq!(preview.nodes[&fixed], rect(335.0, 205.0, 100.0, 60.0));
    let folded = preview.nodes[&container];
    assert_eq!(folded.size, CanvasSize::new(100.0, 44.0));
    let follower_delta = folded.origin - point(240.0, 240.0);
    assert_eq!(
        preview.nodes[&hidden].origin,
        point(250.0, 258.0) + follower_delta
    );
    assert_eq!(
        engine.view().effective_node_rect(b, &presentation),
        Some(preview.nodes[&b])
    );
    let live = frame(&mut engine, &store);
    let item = live
        .edge_plan
        .resting_edges
        .iter()
        .find(|item| item.authored_edge() == Some(edge))
        .unwrap();
    assert!(matches!(item.path, EdgePathRef::Dynamic(_)));
    assert_ne!(
        live.edge_plan.path(item, engine.view()),
        Some((&original_path).into())
    );
    assert_eq!(store.graph(), &graph);
    let result = send(&mut engine, &mut store, CanvasInput::PointerUp(end));
    let Some(ApplyOutcome::Applied(receipt)) = result.last_apply_outcome().cloned() else {
        panic!("atomic resize")
    };
    assert_eq!(receipt.revisions.geometry, 1);
    assert_eq!(store.node(a).unwrap().pos, point(175.0, 145.0));
    assert_eq!(
        store.node(hidden).unwrap().pos,
        point(250.0, 258.0) + follower_delta
    );
    assert_eq!(
        store.node(container).unwrap().sizing,
        graph.node(container).unwrap().sizing
    );
    let resized = store.graph().clone();
    assert!(store.undo());
    assert_eq!(store.graph(), &graph);
    assert!(!store.undo());
    assert!(store.redo());
    assert_eq!(store.graph(), &resized);
}

#[test]
fn group_resize_snaps_outer_edges_clamps_member_size_and_obeys_handle_setting() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(1, 100.0, 100.0).with_resizable(true));
    let b = graph.add_node(card(2, 300.0, 180.0).with_resizable(true));
    graph.add_node(card(3, 500.0, 300.0));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.scene.resize_handle_style = ResizeHandleStyle::EightHandles;
    profile.gestures.min_node_size = CanvasSize::new(50.0, 35.0);
    profile.gestures.alignment_snap_px = Some(6.0);
    let mut engine = CanvasEngine::new(profile);
    select(&mut engine, &store, [a, b]);
    let before = frame(&mut engine, &store);
    let at = group_handle(&before, ResizeHandle::Right);
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(pointer(at.x, at.y, 1.0)),
    );
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(496.0, at.y, 1.1)),
    );
    let preview = engine.presentation(&store).group_resize.unwrap();
    assert_eq!(preview.bounds.right(), 500.0);
    assert!(
        preview
            .guides
            .iter()
            .any(|guide| guide.axis == AlignmentAxis::Vertical && guide.coordinate == 500.0)
    );
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(110.0, at.y, 1.2)),
    );
    let preview = engine.presentation(&store).group_resize.unwrap();
    for id in [a, b] {
        assert_eq!(preview.nodes[&id].size.width, 50.0);
    }
    send(&mut engine, &mut store, CanvasInput::PointerCancel);
    profile.scene.show_resize_handles = false;
    engine.set_profile(profile);
    let locked = frame(&mut engine, &store);
    assert!(locked.group_resize_handles().is_empty() && locked.group_resize_bounds.is_none());
}

#[test]
fn group_resize_starts_from_the_actual_size_of_compact_members() {
    let mut graph: Graph = Graph::new();
    let compact_size = CanvasSize::new(40.0, 24.0);
    let compact = graph.add_node(
        card(1, 100.0, 100.0)
            .with_fixed_size(compact_size)
            .with_resizable(true),
    );
    let regular = graph.add_node(card(2, 300.0, 200.0).with_resizable(true));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.gestures.min_node_size = CanvasSize::new(80.0, 48.0);
    profile.gestures.alignment_snap_px = None;
    profile.gestures.grid_snap = None;
    let mut engine = CanvasEngine::new(profile);
    select(&mut engine, &store, [compact, regular]);
    let before = frame(&mut engine, &store);
    let bounds = before
        .group_resize_bounds
        .unwrap()
        .to_canvas_rect(engine.viewport())
        .unwrap();
    let at = group_handle(&before, ResizeHandle::BottomRight);
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(pointer(at.x, at.y, 1.0)),
    );
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(at.x + 8.0, at.y + 8.0, 1.1)),
    );
    let growth = engine.presentation(&store).group_resize.unwrap();
    assert_eq!(growth.bounds.right(), bounds.right() + 8.0);
    assert_eq!(growth.bounds.bottom(), bounds.bottom() + 8.0);
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(pointer(at.x - 8.0, at.y - 8.0, 1.2)),
    );
    let shrink = engine.presentation(&store).group_resize.unwrap();
    assert_eq!(shrink.bounds, bounds);
    assert_eq!(shrink.nodes[&compact].size, compact_size);
}

#[test]
fn equal_spacing_snaps_between_neighbors_and_continues_sequences() {
    for (vertical, a, b, start, raw, snapped) in [
        (false, 100.0, 400.0, 235.0, 253.0, 250.0),
        (true, 100.0, 210.0, 340.0, 323.0, 320.0),
    ] {
        let coords = |along| {
            if vertical {
                (240.0, along)
            } else {
                (along, 220.0)
            }
        };
        let mut graph: Graph = Graph::new();
        for (id, along) in [(1, a), (2, b)] {
            let (x, y) = coords(along);
            graph.add_node(card(id, x, y));
        }
        let (x, y) = coords(start);
        let moving = graph.add_node(card(3, x, y));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(CanvasProfile::workflow());
        let (x, y) = coords(start);
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(pointer(x + 40.0, y + 30.0, 1.0)),
        );
        let (x, y) = coords(raw);
        let mut end = pointer(x + 40.0, y + 30.0, 1.1);
        send(&mut engine, &mut store, CanvasInput::PointerMove(end));
        let preview = engine.presentation(&store);
        let (x, y) = coords(snapped);
        assert_eq!(
            engine
                .view()
                .effective_node_rect(moving, &preview)
                .unwrap()
                .origin,
            point(x, y)
        );
        let [guide] = preview.spacing_guides.as_slice() else {
            panic!("one spacing guide")
        };
        assert_eq!(
            guide.axis,
            if vertical {
                AlignmentAxis::Vertical
            } else {
                AlignmentAxis::Horizontal
            }
        );
        assert_eq!(guide.gap, 50.0);
        close(guide.span_a.0.distance_to(guide.span_a.1), 50.0);
        close(guide.span_b.0.distance_to(guide.span_b.1), 50.0);
        end.modifiers.alt = true;
        send(
            &mut engine,
            &mut store,
            CanvasInput::ModifiersChanged(end.modifiers),
        );
        let free = engine.presentation(&store);
        assert!(free.spacing_guides.is_empty());
        let (x, y) = coords(raw);
        assert_eq!(
            engine
                .view()
                .effective_node_rect(moving, &free)
                .unwrap()
                .origin,
            point(x, y)
        );
    }
}
