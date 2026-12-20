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
    assert_eq!(visible.pan_delta_view, ViewPoint::default());
    assert!(!engine.apply_reveal(&store, &visible, None).redraw);

    let target = rect(600., 100., 60., 100.);
    let clipped = engine.plan_reveal(&store, target, SIZE, options).unwrap();
    assert_eq!(clipped.pan_delta_view, ViewPoint::new(-26., 0.));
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
    let mut profile = CanvasProfile::default();
    profile.camera.safe_insets = ViewInsets::all(10.);
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, SIZE);
    engine.finish_frame(&store, mount, []);
    let panel = engine.minimap_panel_rect().unwrap();
    engine.set_occluders(vec![ViewRect::new(
        ViewPoint::default(),
        ViewSize::new(120., 700.),
    )]);
    let options = RevealOptions::default();
    let target = rect(80., 570., 80., 60.);
    let plan = engine.plan_reveal(&store, target, SIZE, options).unwrap();
    assert_eq!(
        plan.pan_delta_view,
        ViewPoint::new(40., panel.origin.y - 630.)
    );
    assert!(
        !engine
            .plan_reveal(&store, target, SIZE, options.with_respect_occluders(false))
            .unwrap()
            .moved
    );
    engine.set_occluders(vec![ViewRect::new(ViewPoint::default(), SIZE)]);
    engine.set_minimap_override(Some(None), None);
    let target = rect(5., 10., 20., 20.);
    assert_eq!(
        engine
            .plan_reveal(&store, target, SIZE, options)
            .unwrap()
            .pan_delta_view,
        ViewPoint::new(29., 24.)
    );
    assert_eq!(
        engine
            .plan_reveal(&store, target, SIZE, options.with_insets(ViewInsets::ZERO))
            .unwrap()
            .pan_delta_view,
        ViewPoint::new(19., 14.)
    );
}

#[test]
fn subrect_is_relative_to_the_card_and_zoom_policy_respects_limits() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(Node::new("topic", CanvasPoint::new(100., 120.), ()));
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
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
    assert_eq!(plan.pan_delta_view, ViewPoint::new(-112., 0.));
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
        assert_eq!(zoomed.pan_delta_view, ViewPoint::default());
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
        [CanvasEvent::ViewportChanged {
            origin: ChangeOrigin::Programmatic,
            ..
        }]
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
    let mut profile = CanvasProfile::default();
    profile.scene.handle_hit_radius_px = 18.;
    let mut engine = CanvasEngine::new(profile);
    let mount = engine.begin_frame(&store, SIZE);
    let mut frame = engine.finish_frame(&store, mount, []);
    let center = frame.edge_labels[0].screen_pos;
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
        HitTarget::Edge(edge)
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
    assert_eq!(plan.pan_delta_view.x, 74.);
    assert_eq!(plan.restore.previous_focus_root, None);
    assert!(!plan.exit_focus_root);
}

#[test]
fn zoom_deadbands_track_the_last_mount_in_both_directions() {
    use NodeLod::*;
    let store = GraphStore::new(Graph::<()>::new());
    let mut profile = CanvasProfile::default();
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
    let mut profile = CanvasProfile::default();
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
