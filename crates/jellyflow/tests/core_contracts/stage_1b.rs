use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(1000., 700.);

fn rect(x: f32, y: f32, width: f32, height: f32) -> RevealTarget {
    RevealTarget::CanvasRect(CanvasRect::new(
        CanvasPoint::new(x, y),
        CanvasSize::new(width, height),
    ))
}

#[test]
fn reveal_moves_only_the_clipped_axis_and_plans_from_the_destination() {
    let store = GraphStore::new(Graph::<()>::new());
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let current = ViewportTransform::new(CanvasPoint::new(8., -10.), 1.5).unwrap();
    engine.set_viewport(current);
    let options = RevealOptions::default().with_respect_occluders(false);
    let visible = engine
        .plan_reveal(&store, rect(100., 120., 20., 20.), SIZE, options)
        .unwrap();
    assert!(!visible.moved);
    assert_eq!(visible.requested_delta_view, ViewPoint::default());
    assert!(!engine.apply_reveal(&store, &visible, None).redraw);

    let target = rect(600., 100., 60., 100.);
    let clipped = engine.plan_reveal(&store, target, SIZE, options).unwrap();
    assert_eq!(clipped.requested_delta_view, ViewPoint::new(-26., 0.));
    assert_eq!(clipped.target_viewport.zoom, current.zoom);
    assert_eq!(
        clipped.target_viewport.pan,
        CanvasPoint::new(8. - 26. / 1.5, -10.)
    );
    assert_eq!(engine.viewport(), current);
    engine.apply_reveal(&store, &clipped, Some(ViewportTransition::millis(200)));
    assert_eq!(engine.viewport_destination(), clipped.target_viewport);
    let again = engine.plan_reveal(&store, target, SIZE, options).unwrap();
    assert!(!again.moved);
    assert_eq!(again.restore.viewport, clipped.target_viewport);
    engine.restore_reveal(&store, &clipped.restore, None);
    assert_eq!(engine.viewport(), current);
    assert!(!engine.can_navigate_back() && !engine.needs_tick());
}

#[test]
fn reveal_avoids_edge_panels_and_keeps_a_safe_area_under_total_occlusion() {
    let store = GraphStore::new(Graph::<()>::new());
    let mut profile = jellyflow::CanvasProfile::default();
    profile.camera.safe_insets = ViewInsets::all(10.);
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, SIZE);
    engine.finish_frame(&store, mount, []);
    assert!(engine.minimap_panel_rect().is_some());
    engine.set_occluders(&[ViewRect::new(
        ViewPoint::default(),
        ViewSize::new(120., 700.),
    )]);
    let options = RevealOptions::default();
    let target = rect(80., 570., 80., 60.);
    let plan = engine.plan_reveal(&store, target, SIZE, options).unwrap();
    assert_eq!(plan.requested_delta_view, ViewPoint::new(40., 0.));
    assert!(
        !engine
            .plan_reveal(&store, target, SIZE, options.with_respect_occluders(false))
            .unwrap()
            .moved
    );
    engine.set_occluders(&[ViewRect::new(ViewPoint::default(), SIZE)]);
    engine.set_minimap_override(Some(None), None);
    let target = rect(5., 10., 20., 20.);
    assert_eq!(
        engine
            .plan_reveal(&store, target, SIZE, options)
            .unwrap()
            .requested_delta_view,
        ViewPoint::new(29., 24.)
    );
    assert_eq!(
        engine
            .plan_reveal(&store, target, SIZE, options.with_insets(ViewInsets::ZERO))
            .unwrap()
            .requested_delta_view,
        ViewPoint::new(19., 14.)
    );
}

#[test]
fn subrect_is_relative_to_the_card_and_zoom_policy_respects_limits() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(Node::new("topic", CanvasPoint::new(100., 120.), ()));
    let store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::default();
    profile.camera.zoom_range = ZoomRange::new(0.25, 2.);
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    let options = RevealOptions::default()
        .with_margin_px(0.)
        .with_respect_occluders(false);
    let target = RevealTarget::NodeSubRect {
        node,
        local_rect: CanvasRect::new(CanvasPoint::new(12., 40.), CanvasSize::new(2000., 32.)),
    };
    let plan = engine.plan_reveal(&store, target, SIZE, options).unwrap();
    assert!(plan.oversized);
    assert_eq!(plan.requested_delta_view, ViewPoint::new(-112., 0.));
    let fit = engine
        .plan_reveal(
            &store,
            target,
            SIZE,
            options.with_zoom_policy(RevealZoomPolicy::FitIfOversized),
        )
        .unwrap();
    assert_eq!(fit.target_viewport.zoom, 0.5);
    assert!(!fit.oversized);
    for (minimum, expected) in [(0.5, 1.), (1.5, 1.5), (5., 2.)] {
        let zoomed = engine
            .plan_reveal(
                &store,
                rect(490., 340., 20., 20.),
                SIZE,
                options.with_zoom_policy(RevealZoomPolicy::MinZoom(minimum)),
            )
            .unwrap();
        assert_eq!(zoomed.target_viewport.zoom, expected);
        assert_eq!(zoomed.requested_delta_view, ViewPoint::default());
        assert_eq!(zoomed.moved, expected != 1.);
        let mut camera = engine.clone();
        assert_eq!(
            camera.apply_reveal(&store, &zoomed, None).redraw,
            zoomed.moved
        );
        assert_eq!(camera.viewport().zoom, expected);
        let center = zoomed
            .target_viewport
            .screen_point_for_canvas(CanvasPoint::new(500., 350.))
            .unwrap();
        assert!(center.distance_to(ViewPoint::new(500., 350.)) < 0.001);
    }
    assert!(
        engine
            .plan_reveal(
                &store,
                RevealTarget::NodeSubRect {
                    node,
                    local_rect: CanvasRect::default(),
                },
                SIZE,
                options
            )
            .is_none()
    );
}

#[test]
fn reveal_restores_only_its_own_fold_and_focus_changes() {
    let mut graph: Graph = Graph::new();
    let card = || Node::new("topic", CanvasPoint::new(100., 100.), ());
    let root = graph.add_node(card().with_collapsed(true));
    let middle = graph.add_node(card().with_branch_parent(root, 1));
    let parent = graph.add_node(card().with_branch_parent(middle, 1));
    let leaf = graph.add_node(card().with_branch_parent(parent, 1));
    let other = graph.add_node(card());
    let mut hidden = card();
    hidden.hidden = true;
    let hidden = graph.add_node(hidden);
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_view_collapsed(&store, parent, Some(true));
    let options = RevealOptions::default();
    let target = RevealTarget::Node(leaf);
    assert!(
        engine
            .plan_reveal(&store, RevealTarget::Node(hidden), SIZE, options)
            .is_none()
    );
    assert!(
        engine
            .plan_reveal(&store, target, SIZE, options.with_allow_unfold(false))
            .is_none()
    );
    assert!(engine.set_focus_root(&store, Some(other)));
    assert!(engine.plan_reveal(&store, target, SIZE, options).is_none());
    let plan = engine
        .plan_reveal(
            &store,
            target,
            SIZE,
            options.with_allow_exit_focus_root(true),
        )
        .unwrap();
    assert_eq!(plan.unfolded_ancestors, [root, parent]);
    assert_eq!(plan.restore.unfolded_ancestors, [root, parent]);
    assert_eq!(plan.restore.previous_focus_root, Some(Some(other)));
    assert!(plan.exit_focus_root && !plan.moved);
    assert!(!engine.view().is_node_effectively_visible(leaf));
    assert!(engine.apply_reveal(&store, &plan, None).redraw);
    assert_eq!(engine.view().focus_root(), None);
    assert!(engine.view().is_node_effectively_visible(leaf));
    engine.set_view_collapsed(&store, middle, Some(true));
    assert!(engine.restore_reveal(&store, &plan.restore, None).redraw);
    assert_eq!(engine.view().focus_root(), Some(other));
    for id in [root, middle, parent] {
        assert!(engine.view().is_collapsed(id));
    }
    assert!(!store.can_undo() && !engine.can_navigate_back() && !engine.needs_tick());
}

#[test]
fn world_shift_cancels_the_flight_and_pins_the_rendered_pixel() {
    let mut engine = CanvasEngine::default();
    let before = ViewportTransform::new(CanvasPoint::new(-21., 35.), 1.75).unwrap();
    engine.set_viewport(before);
    engine.animate_viewport_to(
        ViewportTransform::default(),
        ViewportTransition::millis(300),
    );
    for invalid in [CanvasPoint::default(), CanvasPoint::new(1., f32::INFINITY)] {
        assert!(!engine.compensate_world_shift(invalid).redraw);
        assert!(engine.needs_tick());
    }
    let card = CanvasPoint::new(123., 87.);
    let shift = CanvasPoint::new(41.5, -18.25);
    let effects = engine.compensate_world_shift(shift);
    assert!(matches!(
        effects.events.as_slice(),
        [
            CanvasEvent::ViewportChanged {
                origin: ChangeOrigin::Programmatic,
                ..
            },
            CanvasEvent::ViewportSettled(_)
        ]
    ));
    assert_eq!(
        before.screen_point_for_canvas(card),
        engine.viewport().screen_point_for_canvas(card + shift)
    );
    assert_eq!(engine.viewport_destination(), engine.viewport());
    assert!(!effects.needs_tick && !engine.needs_tick() && !engine.can_navigate_back());
}

#[test]
fn measured_label_replaces_radius_picking_until_the_next_completed_frame() {
    let mut graph: Graph = Graph::new();
    let card = |x| {
        Node::new("topic", CanvasPoint::new(x, 120.), ())
            .with_fixed_size(CanvasSize::new(160., 80.))
    };
    let a = graph.add_node(card(100.));
    let b = graph.add_node(card(500.));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_label("reference"));
    let mut store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::default();
    profile.scene.handle_hit_radius_px = 18.;
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, SIZE);
    let mut frame = engine.finish_frame(&store, mount, []);
    let center = frame.edge_labels()[0].screen_pos;
    let pill = ViewRect::new(
        ViewPoint::new(center.x - 70., center.y - 13.),
        ViewSize::new(140., 26.),
    );
    let outside = ViewPoint::new(center.x, center.y + 15.);
    assert_eq!(
        frame.hit_plan.pick(engine.view(), &store, outside),
        HitTarget::Edge(edge)
    );
    frame.hit_plan.register_edge_label_bounds(edge, pill);
    for dx in [-69., 0., 69.] {
        let point = ViewPoint::new(center.x + dx, center.y + 11.);
        assert_eq!(
            frame.hit_plan.pick(engine.view(), &store, point),
            HitTarget::Edge(edge)
        );
    }
    assert_eq!(
        frame.hit_plan.pick(engine.view(), &store, outside),
        HitTarget::Background
    );
    let other = EdgeId::from_u64(88);
    frame.hit_plan.register_edge_label_bounds(other, pill);
    assert_eq!(
        frame.hit_plan.pick(engine.view(), &store, center),
        HitTarget::Edge(other)
    );
    frame.hit_plan.register_edge_label_bounds(edge, pill);
    assert_eq!(
        frame.hit_plan.pick(engine.view(), &store, center),
        HitTarget::Edge(edge)
    );
    frame
        .hit_plan
        .register_edge_label_bounds(other, ViewRect::default());
    frame
        .hit_plan
        .register_edge_label_bounds(edge, ViewRect::default());
    assert!(frame.hit_plan.all_edge_label_bounds().is_empty());
    engine.register_edge_label_bounds(edge, pill);
    engine.register_edge_label_bounds(edge, pill);
    assert_eq!(
        engine.hit_plan().unwrap().all_edge_label_bounds(),
        &[(edge, pill)]
    );
    engine.set_minimap_override(Some(None), None);
    assert!(engine.hit_plan().is_none());
    let sample = PointerSample::new(
        ViewPoint::new(center.x + 69., center.y + 11.),
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        1.,
        1,
    );
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(sample),
        InputContext::default(),
    );
    assert_eq!(
        engine.presentation(&store).hovered_target,
        HitTarget::EdgeLabel(edge, 0)
    );
    let mount = engine.begin_frame(&store, SIZE);
    engine.finish_frame(&store, mount, []);
    assert_eq!(engine.hit_plan().unwrap().edge_label_bounds(edge), None);
}

#[test]
fn reveal_ignores_focus_and_geometry_from_another_document() {
    let mut first: Graph = Graph::new();
    let focus = first.add_node(Node::new("focus", CanvasPoint::default(), ()));
    let reused = first.add_node(Node::new("old", CanvasPoint::new(100., 100.), ()));
    let mut engine = CanvasEngine::default();
    engine.set_focus_root(&GraphStore::new(first), Some(focus));
    let mut second: Graph = Graph::new();
    second.add_node(Node::new("new", CanvasPoint::new(-50., 100.), ()).with_id(reused));
    let store = GraphStore::new(second);
    let plan = engine
        .plan_reveal(
            &store,
            RevealTarget::Node(reused),
            SIZE,
            RevealOptions::default(),
        )
        .unwrap();
    assert_eq!(plan.requested_delta_view.x, 74.);
    assert_eq!(plan.restore.previous_focus_root, None);
    assert!(!plan.exit_focus_root);
}

#[test]
fn zoom_deadbands_track_the_last_mount_in_both_directions() {
    use NodeLod::*;
    let store = GraphStore::new(Graph::<()>::new());
    let mut profile = jellyflow::CanvasProfile::default();
    profile.scene.compact_zoom = Some(0.36);
    profile.scene.overview_zoom = Some(0.16);
    profile.scene.lod_hysteresis = 0.04;
    let mut engine = CanvasEngine::new(profile);
    for (zoom, expected) in [
        (0.5, Full),
        (0.35, Full),
        (0.37, Full),
        (0.33, Full),
        (0.31, Compact),
        (0.37, Compact),
        (0.35, Compact),
        (0.39, Compact),
        (0.41, Full),
        (0.11, Overview),
        (0.19, Overview),
        (0.21, Compact),
        (0.13, Compact),
        (0.11, Overview),
        (0.5, Full),
    ] {
        engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), zoom).unwrap());
        assert_eq!(engine.lod(), expected);
        let mount = engine.begin_frame(&store, SIZE);
        assert_eq!(mount.lod, expected);
        assert_eq!(engine.finish_frame(&store, mount, []).lod, expected);
        assert!(!engine.needs_tick());
    }
    let options = profile.scene.layout_options(SIZE);
    assert_eq!(options.resolve_lod(0.35), Compact);
    for h in [0., -1., f32::NAN, f32::INFINITY] {
        assert_eq!(
            options
                .with_previous_lod(Some(Full))
                .with_lod_hysteresis(h)
                .resolve_lod(0.35),
            Compact
        );
    }
}

#[test]
fn per_card_lod_precedence_protects_canonical_measurements() {
    use NodeLod::*;
    let mut graph: Graph = Graph::new();
    let card = |x| Node::new("card", CanvasPoint::new(x, 100.), ());
    let selected = graph.add_node(card(100.));
    let editing = graph.add_node(card(400.));
    let plain = graph.add_node(card(700.));
    let offscreen = graph.add_node(card(10000.));
    let store = GraphStore::new(graph);
    let mut profile = jellyflow::CanvasProfile::default();
    profile.scene.compact_zoom = Some(0.7);
    profile.scene.overview_zoom = Some(0.3);
    profile.scene.keep_selected_full_lod = true;
    profile.scene.include_unmeasured_offscreen = true;
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, SIZE);
    let canonical = CanvasSize::new(180., 90.);
    let measure = |id, size| NodeMeasurement::new(id, size, PortMeasurement::Empty);
    let ids = [selected, editing, plain];
    engine.finish_frame(&store, mount, ids.map(|id| measure(id, canonical)));
    engine.select_node(&store, Some(selected));
    engine.set_editing_node(Some(editing));
    engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.5).unwrap());
    let tiers = |mount: &MountPlan| {
        ids.map(|id| {
            mount
                .foreground_nodes
                .iter()
                .find(|n| n.id == id)
                .unwrap()
                .lod
        })
    };
    assert_eq!(
        tiers(&engine.begin_frame(&store, SIZE)),
        [Full, Full, Compact]
    );
    assert!(engine.set_node_lod_override(selected, Some(Overview)));
    assert!(!engine.set_node_lod_override(selected, Some(Overview)));
    assert!(engine.set_node_lod_override(offscreen, Some(Compact)));
    assert_eq!(engine.view().node_lod_override(selected), Some(Overview));
    let mount = engine.begin_frame(&store, SIZE);
    assert_eq!(tiers(&mount), [Overview, Full, Compact]);
    assert_eq!(mount.measure_only_nodes[0].lod, Full);
    let updated = CanvasSize::new(90., 42.);
    engine.finish_frame(&store, mount, ids.map(|id| measure(id, updated)));
    assert_eq!(engine.view().node_size(editing), Some(updated));
    for id in [selected, plain] {
        assert_eq!(engine.view().node_size(id), Some(canonical));
    }
    engine.clear_node_lod_overrides();
    assert_eq!(engine.view().node_lod_override(selected), None);
    engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.2).unwrap());
    assert_eq!(tiers(&engine.begin_frame(&store, SIZE)), [Overview; 3]);
    engine.set_node_lod_override(plain, Some(Full));
    assert_eq!(
        tiers(&engine.begin_frame(&store, SIZE)),
        [Overview, Overview, Full]
    );
    assert!(engine.set_node_lod_override(plain, None));
}

#[test]
fn lod_single_boundaries_are_stable_across_mounts() {
    use NodeLod::*;
    let store = GraphStore::new(Graph::<()>::new());
    for (compact, overview, low) in [
        (None, Some(0.5), Overview),
        (Some(0.5), None, Compact),
        (Some(0.3), Some(0.5), Overview),
        (Some(0.5), Some(0.5), Overview),
        (Some(f32::NAN), Some(0.5), Overview),
        (Some(0.5), Some(f32::INFINITY), Compact),
        (Some(-0.2), Some(0.5), Overview),
    ] {
        let mut profile = jellyflow::CanvasProfile::default();
        profile.scene.compact_zoom = compact;
        profile.scene.overview_zoom = overview;
        profile.scene.lod_hysteresis = 0.0625;
        let mut engine = CanvasEngine::new(profile);
        for (zoom, expected) in [
            (1., Full),
            (0.4375, Full),
            (0.4, low),
            (0.54, low),
            (0.5625, Full),
            (0.2, low),
            (1., Full),
        ] {
            engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), zoom).unwrap());
            for _ in 0..4 {
                let mount = engine.begin_frame(&store, SIZE);
                assert_eq!(mount.lod, expected, "{compact:?} {overview:?} {zoom}");
                assert_eq!(engine.finish_frame(&store, mount, []).lod, expected);
            }
        }
    }
}

#[test]
fn reveal_uses_nearest_clear_area_and_leaves_clear_targets_alone() {
    let store = GraphStore::new(Graph::<()>::new());
    let mut engine = CanvasEngine::default();
    let panel = |x, y, w, h| ViewRect::new(ViewPoint::new(x, y), ViewSize::new(w, h));
    engine.set_minimap_override(Some(Some(panel(800., 500., 200., 200.))), None);
    engine.set_occluders(&[panel(400., 200., 200., 300.), panel(330., 200., 60., 300.)]);
    let options = RevealOptions::default().with_margin_px(0.);
    for (target, expected) in [
        (rect(720., 590., 60., 40.), ViewPoint::default()),
        (rect(780., 560., 40., 30.), ViewPoint::new(-20., 0.)),
        (rect(550., 300., 20., 30.), ViewPoint::new(50., 0.)),
        (rect(401., 300., 20., 30.), ViewPoint::new(-91., 0.)),
        (rect(500., 180., 20., 30.), ViewPoint::new(0., -10.)),
        (rect(990., 50., 20., 30.), ViewPoint::new(-10., 0.)),
    ] {
        let plan = engine.plan_reveal(&store, target, SIZE, options).unwrap();
        assert_eq!(plan.requested_delta_view, expected);
        assert_eq!(plan.moved, expected != ViewPoint::default());
        engine.apply_reveal(&store, &plan, None);
        assert!(
            !engine
                .plan_reveal(&store, target, SIZE, options)
                .unwrap()
                .moved
        );
        engine.restore_reveal(&store, &plan.restore, None);
    }
}

#[test]
fn reveal_undo_inherits_document_folds_and_protects_new_focus_and_other_sources() {
    let mut graph: Graph = Graph::new();
    let card = || Node::new("topic", CanvasPoint::new(1300., 100.), ());
    let root = graph.add_node(card());
    let parent = graph.add_node(card().with_branch_parent(root, 0));
    let leaf = graph.add_node(card().with_branch_parent(parent, 0));
    let a = graph.add_node(card());
    let b = graph.add_node(card());
    let mut store = GraphStore::new(graph);
    let other = GraphStore::new(Graph::<()>::new());
    store.set_collapsed(root, true).unwrap();
    let mut engine = CanvasEngine::default();
    engine.set_view_collapsed(&store, parent, Some(true));
    engine.set_focus_root(&store, Some(a));
    let options = RevealOptions::default().with_allow_exit_focus_root(true);
    let plan = engine
        .plan_reveal(&store, RevealTarget::Node(leaf), SIZE, options)
        .unwrap();
    assert_eq!(
        plan.restore.previous_fold_overrides,
        [(root, None), (parent, Some(true))]
    );
    assert_eq!(plan.source_id, store.source_id());
    assert_eq!(plan.restore.source_id, store.source_id());
    assert!(!engine.apply_reveal(&other, &plan, None).redraw);
    assert_eq!(engine.view().focus_root(), Some(a));
    assert!(engine.apply_reveal(&store, &plan, None).redraw);
    assert!(engine.view().is_node_effectively_visible(leaf));
    assert!(!engine.restore_reveal(&other, &plan.restore, None).redraw);
    assert_eq!(engine.viewport(), plan.target_viewport);
    assert_eq!(engine.document(), Some(store.source_id()));
    engine.set_focus_root(&store, Some(b));
    engine.restore_reveal(&store, &plan.restore, None);
    assert_eq!(engine.view().focus_root(), Some(b));
    assert!(store.undo());
    engine.sync(&store);
    assert!(!engine.view().is_collapsed(root));
    assert!(engine.view().is_collapsed(parent));
    let plan = engine
        .plan_reveal(&store, RevealTarget::Node(leaf), SIZE, options)
        .unwrap();
    engine.apply_reveal(&store, &plan, None);
    store.delete([parent, b], []);
    engine.restore_reveal(&store, &plan.restore, None);
    assert_eq!(engine.view().focus_root(), None);
    assert!(!engine.view().is_collapsed(parent));
    assert!(!engine.needs_tick());
}

#[test]
fn reveal_stops_at_hoist_and_rejects_hidden_summary_ranges_even_under_folds() {
    let mut graph: Graph = Graph::new();
    let card = || Node::new("topic", CanvasPoint::new(120., 100.), ());
    let root = graph.add_node(card().with_collapsed(true));
    let focus = graph.add_node(card().with_branch_parent(root, 0));
    let child = graph.add_node(card().with_branch_parent(focus, 0));
    let mut hidden = card().with_branch_parent(focus, 1);
    hidden.hidden = true;
    let hidden = graph.add_node(hidden);
    let summary = graph.add_node(card().with_branch_summary(BranchSummary::new(focus, [hidden])));
    let leaf = graph.add_node(card().with_branch_parent(summary, 0));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let options = RevealOptions::default();
    for hoist in [None, Some(focus)] {
        engine.set_focus_root(&store, hoist);
        for node in [summary, leaf] {
            assert!(!engine.view().is_node_effectively_visible(node));
            assert!(
                engine
                    .plan_reveal(&store, RevealTarget::Node(node), SIZE, options)
                    .is_none()
            );
        }
    }
    for node in [focus, child] {
        let plan = engine
            .plan_reveal(
                &store,
                RevealTarget::Node(node),
                SIZE,
                options.with_allow_unfold(false),
            )
            .unwrap();
        assert!(plan.unfolded_ancestors.is_empty());
    }
    engine.set_view_collapsed(&store, focus, Some(true));
    let plan = engine
        .plan_reveal(&store, RevealTarget::Node(child), SIZE, options)
        .unwrap();
    assert_eq!(plan.unfolded_ancestors, [focus]);
    engine.set_focus_root(&store, Some(summary));
    assert!(
        engine
            .plan_reveal(&store, RevealTarget::Node(leaf), SIZE, options)
            .is_some()
    );
}

fn move_pointer(engine: &mut CanvasEngine, store: &mut GraphStore, point: ViewPoint) {
    let sample = PointerSample::new(
        point,
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        1.,
        1,
    );
    engine.dispatch(
        store,
        CanvasInput::PointerMove(sample),
        InputContext::default(),
    );
}

#[test]
fn measured_labels_yield_to_handles_and_keep_their_wings() {
    let mut graph: Graph = Graph::new();
    let [a, b] = [120., 600.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 220.), ())
                .with_fixed_size(CanvasSize::new(160., 100.))
                .with_resizable(true),
        )
    });
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::orthogonal())
            .with_label("edge")
            .with_label_placement(EdgeLabelPlacement::canvas_point(CanvasPoint::new(
                420., 120.,
            ))),
    );
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    let mut profile = jellyflow::CanvasProfile::default();
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    let mut engine = CanvasEngine::new(profile);
    let mut selection = Selection::default();
    selection.nodes.insert(a);
    selection.edges.insert(edge);
    engine.set_selection(&store, selection);
    move_pointer(&mut engine, &mut store, ViewPoint::new(400., 270.));
    let mount = engine.begin_frame(&store, SIZE);
    let mut frame = engine.finish_frame(&store, mount, []);
    let bend = frame.bend_handles()[0];
    assert_eq!(
        frame.edge_labels()[0].screen_pos,
        ViewPoint::new(420., 120.)
    );
    assert_eq!(bend.screen_pos, ViewPoint::new(440., 270.));
    assert_eq!(frame.hovered_edge_midpoint, Some((edge, bend.screen_pos)));
    let resize = frame.resize_handles()[0];
    let knob = frame
        .reconnect_knobs()
        .iter()
        .find(|k| k.endpoint == EdgeEndpoint::Target)
        .unwrap();
    let connect = frame.connect_handles()[0];
    for (point, expected) in [
        (bend.screen_pos, HitTarget::Bend(edge)),
        (resize.screen_pos, HitTarget::Resize(a, resize.handle)),
        (knob.screen_pos, HitTarget::Reconnect(edge, knob.endpoint)),
        (connect.screen_pos, HitTarget::Connect(a, connect.side)),
    ] {
        let label = ViewRect::new(
            ViewPoint::new(point.x - 90., point.y - 16.),
            ViewSize::new(180., 32.),
        );
        let mut hits = FrameHits::default();
        hits.push_adornment(a, 0, label);
        hits.push_label(edge, 0, Some(label));
        assert!(engine.publish_frame_hits(&mut frame, hits));
        assert_eq!(frame.hit_plan.pick(engine.view(), &store, point), expected);
        let wing = ViewPoint::new(point.x - 70., point.y + 12.);
        assert_eq!(
            frame.hit_plan.pick(engine.view(), &store, wing),
            HitTarget::Edge(edge)
        );
    }
}

#[test]
fn offscreen_routes_keep_visible_labels_without_adding_wire_hits_or_cuts() {
    for placement in [
        EdgeLabelPlacement::canvas_point(CanvasPoint::new(420., 160.)),
        EdgeLabelPlacement::along_path(0.5).with_normal_offset(300.),
    ] {
        let mut graph: Graph = Graph::new();
        let [a, b] = [120., 600.].map(|x| {
            graph.add_node(
                Node::new("card", CanvasPoint::new(x, -200.), ())
                    .with_fixed_size(CanvasSize::new(160., 100.)),
            )
        });
        let edge = graph.add_edge(
            Edge::between_nodes(a, b)
                .with_route(EdgeRoute::Straight)
                .with_label("edge")
                .with_label_placement(placement),
        );
        let store = GraphStore::new(graph);
        let mut engine = CanvasEngine::default();
        let mount = engine.begin_frame(&store, SIZE);
        let frame = engine.finish_frame(&store, mount, []);
        let label = frame.edge_labels()[0];
        assert_eq!(label.edge, edge);
        assert!(label.screen_pos.y > 0.);
        assert_eq!(
            frame.hit_plan.pick(engine.view(), &store, label.screen_pos),
            HitTarget::Edge(edge)
        );
        let mut view = engine.view().clone();
        assert_eq!(view.pick_view_edge(&store, label.screen_pos, 8.), None);
        assert!(
            view.edges_crossing_segment(
                &store,
                CanvasPoint::new(300., 100.),
                CanvasPoint::new(500., 200.)
            )
            .is_empty()
        );
    }
}

#[test]
fn deferred_hits_keep_mount_lod_but_discard_stale_label_bounds() {
    let mut graph: Graph = Graph::new();
    let [a, b] = [120., 600.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 220.), ())
                .with_fixed_size(CanvasSize::new(240., 140.))
                .with_resizable(true),
        )
    });
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_label("edge"));
    let mut store = GraphStore::new(graph).with_policy(GraphPolicy::default().with_resizable(true));
    let mut profile = jellyflow::CanvasProfile::default();
    profile.scene.compact_zoom = Some(0.8);
    profile.scene.keep_selected_full_lod = false;
    profile.scene.lod_hysteresis = 0.1;
    let mut engine = CanvasEngine::new(profile);
    engine.select_node(&store, Some(a));
    let mount = engine.begin_frame(&store, SIZE);
    engine.finish_frame(&store, mount, []);
    engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.75).unwrap());
    let mount = engine.begin_frame(&store, SIZE);
    let frame = engine.finish_frame(&store, mount, []);
    let handle = frame.resize_handles()[0];
    engine.set_minimap_override(Some(None), None);
    move_pointer(&mut engine, &mut store, handle.screen_pos);
    assert_eq!(
        engine.presentation(&store).hovered_target,
        HitTarget::Resize(a, handle.handle)
    );
    let wing = ViewPoint::new(810., 90.);
    for step in 0..3 {
        let mount = engine.begin_frame(&store, SIZE);
        engine.finish_frame(&store, mount, []);
        engine.register_edge_label_bounds(edge, ViewRect::new(wing, ViewSize::new(100., 20.)));
        match step {
            0 => {
                engine
                    .set_viewport(ViewportTransform::new(CanvasPoint::new(5., 5.), 0.75).unwrap());
            }
            1 => {
                engine.set_viewport(ViewportTransform::default());
            }
            _ => {
                store.disconnect(edge).unwrap();
            }
        }
        move_pointer(&mut engine, &mut store, wing);
        assert_ne!(
            engine.presentation(&store).hovered_target,
            HitTarget::Edge(edge)
        );
        // Changing hover ownership can invalidate the plan again on the first move.
        move_pointer(&mut engine, &mut store, wing);
        assert!(engine.hit_plan().unwrap().edge_label_bounds(edge).is_none());
    }
}

#[test]
fn view_lod_overrides_expire_on_document_switch_and_removal() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(Node::new("card", CanvasPoint::default(), ()));
    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::default();
    view.sync_graph(&store);
    view.set_node_lod_override(node, Some(NodeLod::Overview));
    view.sync_graph(&GraphStore::new(Graph::<()>::new()));
    assert_eq!(view.node_lod_override(node), None);
    view.sync_graph(&store);
    view.set_node_lod_override(node, Some(NodeLod::Overview));
    let mut incremental = view.clone();
    store.delete([node], []);
    let mut delta = GraphDelta::default();
    delta.removed_nodes.push(node);
    incremental.sync_delta(&store, &delta);
    view.sync_graph(&store);
    for v in [incremental, view] {
        assert_eq!(v.node_lod_override(node), None);
    }
}

#[test]
fn accumulated_reveals_restore_appended_document_folds() {
    let mut graph: Graph = Graph::new();
    let card = || Node::new("card", CanvasPoint::new(100., 100.), ());
    let first = graph.add_node(card());
    let first_child = graph.add_node(card().with_branch_parent(first, 0));
    let second = graph.add_node(card());
    let second_child = graph.add_node(card().with_branch_parent(second, 0));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    engine.set_view_collapsed(&store, first, Some(true));
    store.set_collapsed(second, true).unwrap();
    let mut reveal = |node| {
        engine.sync(&store);
        let plan = engine
            .plan_reveal(
                &store,
                RevealTarget::Node(node),
                SIZE,
                RevealOptions::default(),
            )
            .unwrap();
        engine.apply_reveal(&store, &plan, None);
        plan.restore
    };
    let mut restore = reveal(first_child);
    restore
        .unfolded_ancestors
        .extend(reveal(second_child).unfolded_ancestors);
    engine.restore_reveal(&store, &restore, None);
    assert!(engine.view().is_collapsed(first));
    assert!(engine.view().is_collapsed(second));
    assert!(store.undo());
    engine.sync(&store);
    assert!(!engine.view().is_collapsed(second));
}

#[test]
fn restore_chain_preserves_first_overrides_and_rejects_reloads() {
    let mut store = GraphStore::new(Graph::<()>::new());
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let plan = engine
        .plan_reveal(
            &store,
            rect(100., 100., 30., 30.),
            SIZE,
            RevealOptions::default(),
        )
        .unwrap();
    assert_eq!(
        engine.document_key(),
        Some(DocumentKey::from_source(&store))
    );
    assert_eq!(engine.document_key(), Some(plan.document_key()));
    let mut first = plan.restore;
    let [a, b] = [1, 2].map(NodeId::from_u64);
    first.previous_focus_root = Some(None);
    first.previous_fold_overrides = vec![(a, None)];
    first.unfolded_ancestors = vec![a];
    let mut next = first.clone();
    next.viewport.zoom = 2.;
    next.previous_focus_root = Some(Some(a));
    next.previous_fold_overrides = vec![(a, Some(false)), (b, Some(true))];
    next.unfolded_ancestors.push(b);
    assert!(first.merge(&next));
    assert_eq!(first.unfolded_ancestors, [a, b]);
    assert_eq!(first.previous_fold_overrides, [(a, None), (b, Some(true))]);
    assert_eq!(first.viewport, engine.viewport());
    assert_eq!(first.previous_focus_root, Some(None));
    store.reload_graph(store.graph().clone()).unwrap();
    next.source_instance_id = store.instance_id();
    let before = first.clone();
    assert!(!first.merge(&next));
    assert_eq!(first, before);
}

#[test]
fn panel_fit_uses_largest_strip_and_falls_back_under_full_occlusion() {
    let bounds = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(100., 100.));
    let fit = |panel| {
        fit_viewport_avoiding_panel(
            bounds,
            SIZE,
            ViewInsets::ZERO,
            panel,
            0.,
            0.01,
            10.,
            ViewportConstraints::unconstrained(),
        )
        .unwrap()
    };
    for (x, y) in [(0., 0.), (800., 0.), (0., 500.), (800., 500.), (400., 250.)] {
        let panel = ViewRect::new(ViewPoint::new(x, y), ViewSize::new(200., 200.));
        let target = fit(Some(panel));
        assert_eq!(target.zoom, if x == 400. { 4. } else { 7. });
        let at = target
            .screen_point_for_canvas(CanvasPoint::new(50., 50.))
            .unwrap();
        assert!(!panel.contains_point(at));
    }
    assert_eq!(
        fit(Some(ViewRect::new(ViewPoint::default(), SIZE))),
        fit(None)
    );
}
