use super::*;

fn drag(
    engine: &mut CanvasEngine,
    store: &mut GraphStore,
    start: PointerSample,
    end: PointerSample,
) {
    engine.dispatch(
        store,
        CanvasInput::PointerDown(start),
        InputContext::default(),
    );
    engine.dispatch(
        store,
        CanvasInput::PointerMove(end),
        InputContext::default(),
    );
}

#[test]
fn projected_drag_affordance_tracks_internal_rules_and_custom_regions() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(card(100., 100., 120., 80.));
    let mut store = GraphStore::new(graph);
    let mut profile = region_only_profile();
    let mut engine = CanvasEngine::new(profile);
    let custom = CustomDropRegion::new(
        DropRegionId(1),
        CanvasRect::new(CanvasPoint::new(600., 200.), CanvasSize::new(80., 80.)),
    );
    for (regions, rule, expected) in [
        (&[][..], false, false),
        (&[custom][..], false, true),
        (&[][..], false, false),
        (&[][..], true, true),
    ] {
        if rule {
            profile.drop.enable_detach_zone = true;
            engine.set_profile(profile);
        }
        engine.set_custom_drop_regions(regions);
        let f = frame(&mut engine, &store);
        assert_eq!(f.foreground_nodes[0].can_drag, expected);
        drag(
            &mut engine,
            &mut store,
            pointer(140., 140.),
            pointer(380., 300.),
        );
        assert_eq!(
            engine.presentation(&store).dragging_nodes.contains(&node),
            expected
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerCancel,
            InputContext::default(),
        );
    }
}

#[test]
fn mixed_drag_and_nudge_persist_only_free_nodes_and_spring_back_the_projection() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(20., 20., 90., 60.));
    let tree = graph.add_node(card(80., 250., 100., 60.).with_branch_parent(root, 0));
    let free = graph.add_node(card(400., 100., 100., 60.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    engine.sync(&store);
    let projected = CanvasPoint::new(180., 100.);
    engine.set_view_layout_overrides(root, [(tree, projected)], false);
    assert!(engine.view().locks_node_coordinates(root));
    assert!(engine.view().locks_node_coordinates(tree));
    assert!(!engine.view().locks_node_coordinates(free));
    let original = store.node(tree).unwrap().pos;
    engine.set_selection(
        &store,
        Selection {
            nodes: [tree, free].into_iter().collect(),
            ..Default::default()
        },
    );
    let f = frame(&mut engine, &store);
    assert!(f.group_resize_bounds.is_none());
    let end = pointer(310., 330.);
    drag(&mut engine, &mut store, pointer(210., 130.), end);
    let active = engine.presentation(&store);
    assert!(active.dragging_nodes.contains(&tree) && active.dragging_nodes.contains(&free));
    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(end),
        InputContext::default(),
    );
    assert_eq!(store.node(tree).unwrap().pos, original);
    let moved = store.node(free).unwrap().pos;
    assert_eq!(moved, CanvasPoint::new(500., 300.));
    assert!(engine.is_layout_animating());
    for _ in 0..120 {
        engine.tick(&store, 0.016);
    }
    assert_eq!(engine.presented_pos(tree), Some(projected));
    assert_eq!(engine.presented_pos(free), Some(moved));
    for undo in [true, false] {
        if undo {
            engine.undo(&mut store);
        } else {
            engine.redo(&mut store);
        }
        assert_eq!(
            store.node(free).unwrap().pos,
            if undo {
                CanvasPoint::new(400., 100.)
            } else {
                moved
            }
        );
        assert_eq!(engine.view().view_resting_pos(tree), Some(projected));
        assert!(engine.view().locks_node_coordinates(tree));
        assert!(engine.view().locks_node_coordinates(root));
    }
    let nudge = KeyBinding::Action(CanvasKeyAction::Nudge {
        dx: 1,
        dy: 0,
        fast: false,
    });
    engine.dispatch_key_binding(&mut store, nudge, focused_ctx());
    assert!(store.node(free).unwrap().pos.x > moved.x);
    assert_eq!(store.node(tree).unwrap().pos, original);
    engine.select_node(&store, Some(tree));
    let stamp = DocumentStamp::of(&store);
    engine.dispatch_key_binding(&mut store, nudge, focused_ctx());
    assert_eq!(DocumentStamp::of(&store), stamp);
}

#[test]
fn hybrid_containers_gate_handles_and_expansion_per_owner() {
    for projected in [false, true] {
        let mut graph: Graph = Graph::new();
        let owner = graph.add_node(container(100., 100., 240., 180.).with_resizable(true));
        let child = graph.add_node(
            card(140., 150., 80., 50.)
                .with_container(owner)
                .with_expand_container(true),
        );
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default();
        profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedNodesOnly;
        profile.scene.resize_handle_style = ResizeHandleStyle::EightHandles;
        let mut engine = CanvasEngine::new(profile);
        engine.select_node(&store, Some(owner));
        if projected {
            let rect = CanvasRect::new(CanvasPoint::new(100., 100.), CanvasSize::new(250., 180.));
            engine.set_view_container_rect_overrides([(owner, rect)]);
        }
        let f = frame(&mut engine, &store);
        assert_eq!(f.resize_handles().is_empty(), projected);
        let before = store.node(owner).unwrap().sizing;
        if !projected {
            let p = f
                .resize_handles()
                .iter()
                .find(|h| h.handle == ResizeHandle::Right)
                .unwrap()
                .screen_pos;
            let end = pointer(p.x + 30., p.y);
            drag(&mut engine, &mut store, pointer(p.x, p.y), end);
            engine.dispatch(
                &mut store,
                CanvasInput::PointerUp(end),
                InputContext::default(),
            );
            assert_ne!(store.node(owner).unwrap().sizing, before);
        }
        engine.select_node(&store, Some(child));
        frame(&mut engine, &store);
        let before = store.node(owner).unwrap().sizing;
        // Keep the pointer inside the owner while the card crosses its right edge.
        // A fully detached card would no longer ask its old frame to expand.
        let end = pointer(340., 175.);
        drag(&mut engine, &mut store, pointer(170., 175.), end);
        assert_eq!(
            engine
                .presentation(&store)
                .node_size_overrides
                .contains_key(&owner),
            !projected
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(end),
            InputContext::default(),
        );
        assert_eq!(store.node(owner).unwrap().sizing == before, projected);
        assert_eq!(store.node(owner).unwrap().pos, CanvasPoint::new(100., 100.));
        assert_eq!(store.node(child).unwrap().container, Some(owner));
        assert!(store.node(child).unwrap().pos.x > 300.);
    }
}

#[test]
fn projection_at_authored_coordinates_still_invalidates_resize_eligibility() {
    let mut graph: Graph = Graph::new();
    let owner = graph.add_node(container(100., 100., 240., 180.).with_resizable(true));
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    engine.select_node(&graph, Some(owner));
    let original = engine.view().node_rect(&graph, owner).unwrap();
    assert!(!frame(&mut engine, &graph).resize_handles().is_empty());
    assert!(engine.set_view_layout_overrides(owner, [(owner, original.origin)], false));
    assert!(frame(&mut engine, &graph).resize_handles().is_empty());
    assert!(engine.clear_view_layout_overrides(Some(owner), false));
    assert!(!frame(&mut engine, &graph).resize_handles().is_empty());
    assert!(engine.set_view_container_rect_overrides([(owner, original)]));
    assert!(frame(&mut engine, &graph).resize_handles().is_empty());
    assert!(engine.set_view_container_rect_overrides([]));
    assert!(!frame(&mut engine, &graph).resize_handles().is_empty());
}

fn region_only_profile() -> CanvasProfile {
    let mut profile = CanvasProfile::projected_mindmap();
    let drop = &mut profile.drop;
    drop.enable_detach_zone = false;
    drop.emit_blank_canvas_drop_request = false;
    drop.merge_mode = DropMergeMode::Disabled;
    drop.child_zone = ChildDropZoneMode::Disabled;
    drop.enable_sibling_reorder = false;
    drop.enable_container_drop = false;
    drop.edge_drop_mode = EdgeDropMode::Disabled;
    assert!(!drop.allows_internal_drop());
    profile
}

#[test]
fn removing_last_region_keeps_freeform_drag_and_discards_its_drop_target() {
    let mut graph: Graph = Graph::new();
    let free = graph.add_node(card(100., 100., 120., 80.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(region_only_profile());
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    engine.set_custom_drop_regions(&[CustomDropRegion::new(
        DropRegionId(1),
        CanvasRect::new(CanvasPoint::new(300., 200.), CanvasSize::new(100., 100.)),
    )]);
    frame(&mut engine, &store);
    drag(
        &mut engine,
        &mut store,
        pointer(140., 140.),
        pointer(340., 240.),
    );
    assert!(matches!(
        engine.presentation(&store).drop_preview.unwrap().intent,
        DropIntent::CustomRegion { .. }
    ));
    engine.set_custom_drop_regions(&[]);
    let end = pointer(380., 280.);
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(end),
        InputContext::default(),
    );
    let preview = engine.presentation(&store);
    assert!(preview.dragging_nodes.contains(&free));
    assert!(matches!(
        preview.drop_preview.unwrap().intent,
        DropIntent::Canvas { .. }
    ));
    let effects = engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(end),
        InputContext::default(),
    );
    assert!(matches!(
        effects.last_apply_outcome(),
        Some(ApplyOutcome::Applied(_))
    ));
    assert_eq!(store.node(free).unwrap().pos, CanvasPoint::new(340., 240.));
}

#[test]
fn disabled_regions_cancel_branch_capture_and_spatial_projection_matches_route_only_locks() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(60., 100., 100., 60.));
    let b = g.add_node(card(360., 100., 100., 60.).with_branch_parent(a, 0));
    let other = g.add_node(card(60., 400., 100., 60.));
    let edge = g.add_edge(Edge::between_nodes(a, other));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(region_only_profile());
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    e.apply_projected_scope_patch(
        &s,
        b,
        [],
        [],
        [DerivedEdgeRoute::new(
            edge,
            vec![CanvasPoint::new(20., 260.)],
        )],
        true,
        false,
    );
    for width in [0., f32::NAN, 60.] {
        e.set_custom_drop_regions(&[CustomDropRegion::new(
            DropRegionId(1),
            CanvasRect::new(CanvasPoint::new(600., 200.), CanvasSize::new(width, 80.)),
        )]);
        let projected = e.spatial_projection(&s);
        let cloned = e.view().clone();
        for view in [e.view(), projected.view(), &cloned] {
            assert!(view.is_node_projected(b) && view.locks_node_coordinates(b));
            assert!(!view.is_node_projected(other));
            assert_eq!(
                view.can_drag_node(&s.policy(), &s.node(b).unwrap()),
                width > 0.
            );
        }
    }
    e.set_selection(
        &s,
        Selection {
            structural_branches: [b].into_iter().collect(),
            ..Default::default()
        },
    );
    let knob = frame(&mut e, &s).branch_reconnect_knobs()[0].1;
    drag(&mut e, &mut s, pointer(knob.x, knob.y), pointer(898., 400.));
    assert!(e.presentation(&s).branch_reconnect.is_some());
    e.set_custom_drop_regions(&[]);
    assert!(e.presentation(&s).branch_reconnect.is_none());
    assert!(!e.has_active_gesture());
    assert!(!e.wake_demand().needs_tick());
}

#[test]
fn undo_creation_of_focus_preserves_sibling_projection() {
    let mut g: Graph = Graph::new();
    let b = g.add_node(card(100., 100., 100., 60.));
    let child = g.add_node(card(300., 100., 100., 60.).with_branch_parent(b, 0));
    let mut s = GraphStore::new(g);
    let a = s.add_node(card(100., 400., 100., 60.)).unwrap();
    let mut e = CanvasEngine::default();
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    e.sync(&s);
    let pos = CanvasPoint::new(510., 280.);
    e.set_view_layout_overrides(b, [(child, pos)], false);
    assert!(e.set_focus_root(&s, Some(a)));
    e.undo(&mut s);
    assert!(s.node(a).is_none());
    assert_eq!(e.view().focus_root(), None);
    assert_eq!(e.view().view_resting_pos(child), Some(pos));
    assert!(e.view().locks_node_coordinates(b) && e.view().locks_node_coordinates(child));
}

#[test]
fn focus_proxy_route_suspends_and_restores_its_label() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(60., 100., 100., 60.));
    let c = g.add_node(container(400., 80., 260., 180.).with_container_collapsed(true));
    let b = g.add_node(
        card(450., 120., 100., 60.)
            .with_branch_parent(a, 0)
            .with_container(c),
    );
    let edge = g.add_edge(Edge::between_nodes(a, b));
    let mut e = CanvasEngine::new(CanvasProfile::projected_mindmap());
    let label = CanvasPoint::new(275., 300.);
    e.apply_projected_scope_patch(
        &g,
        a,
        [],
        [],
        [DerivedEdgeRoute::new(edge, vec![label]).with_label_center(Some(label))],
        true,
        false,
    );
    for focus in [None, Some(a), None] {
        e.set_focus_root(&g, focus);
        frame(&mut e, &g);
        assert_eq!(
            e.view().visible_endpoint_or_proxy(b),
            Some(if focus.is_some() { b } else { c })
        );
        assert_eq!(e.has_active_derived_route(edge), focus.is_none());
        if focus.is_none() {
            assert_eq!(e.view().edge_route(edge).unwrap().path.label.point, label);
        }
    }
}

#[test]
fn persistent_drag_under_focus_uses_document_position_until_projection_resumes() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(80., 100., 100., 60.));
    g.add_node(card(420., 100., 100., 60.).with_branch_parent(a, 0));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
    e.sync(&s);
    let projected = CanvasPoint::new(600., 300.);
    e.set_view_layout_overrides(a, [(a, projected)], false);
    e.set_focus_root(&s, Some(a));
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::PersistentDocument);
    frame(&mut e, &s);
    assert_eq!(e.presented_pos(a), Some(s.node(a).unwrap().pos));
    let end = pointer(230., 310.);
    drag(&mut e, &mut s, pointer(130., 130.), end);
    e.dispatch(&mut s, CanvasInput::PointerUp(end), InputContext::default());
    assert_eq!(s.node(a).unwrap().pos, CanvasPoint::new(180., 280.));
    assert_eq!(e.presented_pos(a), Some(s.node(a).unwrap().pos));
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView);
    assert_eq!(e.presented_pos(a), Some(projected));
    assert_eq!(e.view().pick_node(&s, ViewPoint::new(645., 330.)), Some(a));
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::PersistentDocument);
    assert_eq!(e.view().pick_node(&s, ViewPoint::new(225., 310.)), Some(a));
    let mut other: Graph = Graph::new();
    other.add_node(card(30., 40., 100., 60.).with_id(a));
    e.sync(&other);
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    assert_eq!(
        e.view().view_resting_pos(a),
        Some(CanvasPoint::new(30., 40.))
    );
    assert!(!e.view().locks_node_coordinates(a));
}

#[test]
fn compaction_and_projection_keep_separate_positions_across_cold_profile_resets() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(50., 100., 100., 60.));
    let child = graph.add_node(card(320., 100., 100., 60.).with_branch_parent(root, 0));
    let compact = CanvasPoint::new(240., 120.);
    let projected = CanvasPoint::new(450., 200.);
    let mut engine = CanvasEngine::default();
    engine.sync(&graph);
    engine.set_view_layout_overrides(root, [(child, compact)], false);
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    assert!(!engine.view().locks_node_coordinates(child));
    engine.set_view_layout_overrides(root, [(child, projected)], false);
    engine.reset_profile_preserving_view(CanvasProfile::default());
    frame(&mut engine, &graph);
    assert_eq!(engine.presented_pos(child), Some(compact));
    engine.reset_profile_preserving_view(CanvasProfile::projected_mindmap());
    frame(&mut engine, &graph);
    assert_eq!(engine.presented_pos(child), Some(projected));
}

#[test]
fn paused_scope_edits_preserve_same_root_compaction_and_clear_all_projected_geometry() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(50., 100., 100., 60.));
    let child = graph.add_node(card(320., 100., 100., 60.).with_branch_parent(root, 0));
    let owner = graph.add_node(container(50., 300., 200., 150.));
    let edge = graph.add_edge(Edge::between_nodes(root, child));
    let mut engine = CanvasEngine::default();
    let compact = CanvasPoint::new(220., 120.);
    let projected = CanvasPoint::new(460., 200.);
    let shifted = CanvasPoint::new(90., 180.);
    let bounds = CanvasRect::new(CanvasPoint::new(150., 340.), CanvasSize::new(300., 180.));
    let active = LayoutCoordinatePolicy::ProjectedNodesOnly;
    let paused = LayoutCoordinatePolicy::PersistentDocument;
    engine.set_layout_coordinate_policy(active);
    engine.apply_projected_scope_patch(
        &graph,
        root,
        [(child, projected)],
        [(owner, bounds)],
        [],
        true,
        false,
    );
    engine.set_layout_coordinate_policy(paused);
    engine.set_view_layout_overrides(root, [(child, compact)], false);
    engine.apply_projected_scope_patch(
        &graph,
        root,
        [(root, shifted)],
        [],
        [DerivedEdgeRoute::new(
            edge,
            vec![CanvasPoint::new(300., 80.)],
        )],
        false,
        false,
    );
    assert_eq!(
        engine.presented_pos(root),
        Some(graph.node(root).unwrap().pos)
    );
    assert_eq!(engine.presented_pos(child), Some(compact));
    assert!(!engine.has_active_derived_route(edge));
    engine.set_layout_coordinate_policy(active);
    assert_eq!(engine.presented_pos(root), Some(shifted));
    assert_eq!(engine.presented_pos(child), Some(projected));
    assert_eq!(engine.view().node_rect(&graph, owner), Some(bounds));
    assert!(engine.has_active_derived_route(edge));
    engine.set_layout_coordinate_policy(paused);
    engine.clear_projected_scope(&graph, root, false);
    assert_eq!(engine.presented_pos(child), Some(compact));
    engine.set_layout_coordinate_policy(active);
    for id in [root, child, owner] {
        assert!(!engine.view().locks_node_coordinates(id));
        assert_eq!(engine.presented_pos(id), Some(graph.node(id).unwrap().pos));
    }
    assert!(!engine.has_active_derived_route(edge));
    assert!(engine.view().view_container_rect_overrides().is_empty());
    engine.set_layout_coordinate_policy(paused);
    assert_eq!(engine.presented_pos(child), Some(compact));
}

#[test]
fn selected_projected_parent_still_clamps_its_free_child_on_blank_release() {
    let mut graph: Graph = Graph::new();
    let owner = graph.add_node(container(100., 100., 400., 300.));
    let child = graph.add_node(
        card(140., 150., 80., 50.)
            .with_container(owner)
            .with_extent(NodeExtent::Container),
    );
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    engine.set_selection(
        &store,
        Selection {
            nodes: [owner, child].into_iter().collect(),
            ..Default::default()
        },
    );
    let bounds = CanvasRect::new(CanvasPoint::new(100., 100.), CanvasSize::new(240., 180.));
    engine.set_view_container_rect_overrides([(owner, bounds)]);
    frame(&mut engine, &store);
    let end = pointer(640., 450.);
    drag(&mut engine, &mut store, pointer(170., 175.), end);
    let preview = engine.presentation(&store);
    assert!(preview.dragging_nodes.contains(&owner) && preview.dragging_nodes.contains(&child));
    engine.dispatch(
        &mut store,
        CanvasInput::PointerUp(end),
        InputContext::default(),
    );
    engine.settle_animations();
    assert_eq!(store.node(child).unwrap().container, Some(owner));
    assert_eq!(store.node(child).unwrap().pos, CanvasPoint::new(260., 230.));
    assert_eq!(store.node(owner).unwrap().pos, bounds.origin);
    assert_eq!(engine.view().node_rect(&store, owner), Some(bounds));
}

#[test]
fn locked_resize_uses_projected_anchor_for_preview_extent_and_parent_fit() {
    for handle in [ResizeHandle::Left, ResizeHandle::Top] {
        for expand in [true, false] {
            let mut graph: Graph = Graph::new();
            let owner = graph.add_node(container(100., 100., 240., 180.).with_resizable(true));
            let child = graph.add_node(
                card(110., 130., 100., 60.)
                    .with_container(owner)
                    .with_extent(NodeExtent::Container)
                    .with_expand_container(expand)
                    .with_resizable(true),
            );
            let mut store = GraphStore::new(graph);
            let mut profile = CanvasProfile::default();
            profile.interaction.layout_coordinate_policy =
                LayoutCoordinatePolicy::ProjectedNodesOnly;
            profile.scene.resize_handle_style = ResizeHandleStyle::EightHandles;
            profile.gestures.alignment_snap_px = None;
            let mut engine = CanvasEngine::new(profile);
            engine.select_node(&store, Some(child));
            let anchor = CanvasPoint::new(200., 190.);
            engine.set_view_layout_overrides(child, [(child, anchor)], false);
            let f = frame(&mut engine, &store);
            let p = f
                .resize_handles()
                .iter()
                .find(|h| h.handle == handle)
                .unwrap()
                .screen_pos;
            let (end, size) = if handle == ResizeHandle::Left {
                (
                    pointer(p.x - 80., p.y),
                    CanvasSize::new(if expand { 180. } else { 140. }, 60.),
                )
            } else {
                (
                    pointer(p.x, p.y - 80.),
                    CanvasSize::new(100., if expand { 140. } else { 90. }),
                )
            };
            drag(&mut engine, &mut store, pointer(p.x, p.y), end);
            let preview = engine.presentation(&store);
            let resized = preview.resizing_node.unwrap();
            assert_eq!(resized.pos, anchor);
            assert_eq!(resized.rect, CanvasRect::new(anchor, size));
            assert_eq!(preview.node_size_overrides.contains_key(&owner), expand);
            engine.dispatch(
                &mut store,
                CanvasInput::PointerUp(end),
                InputContext::default(),
            );
            assert_eq!(store.node(child).unwrap().pos, CanvasPoint::new(110., 130.));
            assert_eq!(engine.view().node_rect(&store, child), Some(resized.rect));
            let parent = engine.view().node_rect(&store, owner).unwrap();
            assert_eq!(parent.origin, CanvasPoint::new(100., 100.));
            if expand {
                assert_eq!(parent.size, preview.node_size_overrides[&owner]);
                assert!(
                    parent.right() >= resized.rect.right()
                        && parent.bottom() >= resized.rect.bottom()
                );
            } else {
                assert_eq!(parent.size, CanvasSize::new(240., 180.));
            }
        }
    }
}

#[test]
fn projected_child_bounce_does_not_fit_free_parent() {
    let mut g: Graph = Graph::new();
    let c = g.add_node(container(100., 100., 240., 180.).with_resizable(true));
    let child = g.add_node(
        card(130., 140., 80., 50.)
            .with_container(c)
            .with_expand_container(true),
    );
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    e.sync(&s);
    let pos = CanvasPoint::new(140., 150.);
    e.set_view_layout_overrides(child, [(child, pos)], false);
    frame(&mut e, &s);
    let before = DocumentStamp::of(&s);
    let end = pointer(330., 175.);
    drag(&mut e, &mut s, pointer(170., 175.), end);
    let preview = e.presentation(&s);
    assert!(preview.dragging_nodes.contains(&child));
    assert!(!preview.node_size_overrides.contains_key(&c));
    e.dispatch(&mut s, CanvasInput::PointerUp(end), InputContext::default());
    assert_eq!(DocumentStamp::of(&s), before);
    e.settle_animations();
    assert_eq!(e.presented_pos(child), Some(pos));
}

#[test]
fn projected_container_clamps_free_child_drag_nudge_and_resize() {
    let mut g: Graph = Graph::new();
    let c = g.add_node(container(100., 100., 400., 300.).with_resizable(true));
    let child = g.add_node(
        card(140., 150., 80., 50.)
            .with_container(c)
            .with_expand_container(true)
            .with_extent(NodeExtent::Container)
            .with_resizable(true),
    );
    let mut s = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.scene.resize_handle_style = ResizeHandleStyle::EightHandles;
    let mut e = CanvasEngine::new(profile);
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    e.select_node(&s, Some(child));
    e.set_view_container_rect_overrides([(
        c,
        CanvasRect::new(CanvasPoint::new(100., 100.), CanvasSize::new(240., 180.)),
    )]);
    let f = frame(&mut e, &s);
    let p = f
        .resize_handles()
        .iter()
        .find(|h| h.handle == ResizeHandle::Right)
        .unwrap()
        .screen_pos;
    let end = pointer(460., p.y);
    drag(&mut e, &mut s, pointer(p.x, p.y), end);
    e.dispatch(&mut s, CanvasInput::PointerUp(end), InputContext::default());
    let rect = e.view().node_rect(&s, child).unwrap();
    assert_eq!(rect.right(), 340.);
    frame(&mut e, &s);
    let end = pointer(260., 240.);
    drag(&mut e, &mut s, pointer(200., 175.), end);
    e.dispatch(&mut s, CanvasInput::PointerUp(end), InputContext::default());
    assert_eq!(s.node(child).unwrap().pos, CanvasPoint::new(140., 215.));
    e.dispatch_key_binding(
        &mut s,
        KeyBinding::Action(CanvasKeyAction::Nudge {
            dx: 1,
            dy: 0,
            fast: false,
        }),
        focused_ctx(),
    );
    assert_eq!(s.node(child).unwrap().pos, CanvasPoint::new(140., 215.));
}

#[test]
fn arrangement_writes_only_unlocked_roots_and_followers() {
    let mut g: Graph = Graph::new();
    let c = g.add_node(container(300., 200., 240., 180.).with_resizable(true));
    let member = g.add_node(card(340., 250., 80., 50.).with_container(c));
    let locked = g.add_node(container(630., 100., 200., 180.).with_resizable(true));
    let reference = g.add_node(card(50., 100., 90., 60.));
    let edge = g.add_edge(
        Edge::between_nodes(c, member)
            .with_route(EdgeRoute::orthogonal().with_center(Some(CanvasPoint::new(345., 270.)))),
    );
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedNodesOnly);
    e.sync(&s);
    e.set_view_layout_overrides(locked, [(member, CanvasPoint::new(360., 260.))], false);
    for policy in [
        LayoutCoordinatePolicy::ProjectedNodesOnly,
        LayoutCoordinatePolicy::ProjectedView,
    ] {
        e.set_layout_coordinate_policy(policy);
        let v = e.view();
        let ids = [c, member, reference, locked];
        let batch = plan_align_nodes(&s, v, &s.policy(), ids, AlignAxis::Left);
        if policy == LayoutCoordinatePolicy::ProjectedView {
            assert!(batch.is_none());
        } else {
            let batch = batch.unwrap();
            assert_eq!(
                batch.changes,
                vec![GraphChange::MoveNodes(vec![(
                    c,
                    CanvasPoint::new(50., 200.)
                )])]
            );
            assert!(s.edge(edge).is_some());
        }
        assert!(
            plan_distribute_nodes(&s, v, &s.policy(), ids, DistributeAxis::Horizontal).is_none()
        );
        assert!(
            plan_match_size(
                &s,
                v,
                &s.policy(),
                [locked],
                MatchSizeAxis::Both,
                MatchSizeTarget::Reference(reference)
            )
            .is_none()
        );
    }
}
