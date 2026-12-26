use super::*;
const SIZE: ViewSize = ViewSize::new(800., 600.);
fn card(x: f32, y: f32) -> Node {
    node_at(x, y).with_fixed_size(CanvasSize::new(100., 60.))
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
#[derive(Default)]
struct Host {
    mount: MountPlan,
    frame: FramePlan,
    fx: CanvasEffects,
    overlay: InteractionOverlayScene,
    preview: DropPreviewScene,
}
impl Host {
    fn draw(&mut self, engine: &mut CanvasEngine, store: &GraphStore) {
        engine.begin_frame_into(store, SIZE, &mut self.mount);
        assert_eq!(
            engine.finish_frame_into(store, &mut self.mount, &[], &mut self.frame),
            FinishFrameStatus::Accepted
        );
        build_interaction_overlay_primitives(
            &self.frame,
            &CanvasChromeStyle::egui_defaults(),
            &mut self.overlay,
        );
        build_drop_preview_primitives(
            &self.frame,
            &DropPreviewOptions::egui_defaults(),
            &mut self.preview,
        );
    }
    fn dispatch(&mut self, e: &mut CanvasEngine, s: &mut GraphStore, i: CanvasInput) {
        e.dispatch_into(s, i, Default::default(), &mut self.fx);
    }
}
#[test]
fn changing_deferred_endpoint_reuses_published_paths() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100., 100.));
    let b = graph.add_node(card(490., 200.));
    let edge = graph
        .add_edge(Edge::between_nodes(a, b).with_waypoints(vec![CanvasPoint::new(360., 350.)]));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.frame_budget.max_dirty_routes_per_frame = Some(0);
    let mut engine = CanvasEngine::new(profile);
    let mut host = Host::default();
    host.draw(&mut engine, &store);
    host.dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(pointer(130., 130.)),
    );
    for i in 0..48 {
        let n = allocations(|| {
            host.dispatch(
                &mut engine,
                &mut store,
                CanvasInput::PointerMove(pointer(210. + i as f32, 130.)),
            );
            host.draw(&mut engine, &store);
        });
        assert!(host.frame.presentation.dragging_nodes.contains(&a));
        assert_eq!(host.frame.stats.dirty_edges_resolved, 0);
        assert!(engine.view().edge_route(edge).is_none());
        if i > 10 {
            assert_eq!(n, 0, "frame {i}");
        }
    }
}

#[test]
fn failed_hull_and_retry_reuse_contour_storage() {
    let rect = |x, width| CanvasRect::new(CanvasPoint::new(x, 0.), CanvasSize::new(width, 100.));
    let valid = [rect(0., 100.)];
    let wide = [rect(-3e38, 1e38), rect(2e38, 1e38)];
    let mut scratch = HullScratch::default();
    let mut retry = || {
        assert!(compute_rounded_hull_with_scratch(&wide, 0., 4., &mut scratch).is_none());
        assert!(compute_rounded_hull_with_scratch(&valid, 0., 4., &mut scratch).is_some());
        assert!(compute_rounded_hull_with_scratch(&[], 0., 4., &mut scratch).is_none());
    };
    retry();
    assert_eq!(allocations(|| (0..32).for_each(|_| retry())), 0);
}

#[test]
fn connection_rejects_closest_port_and_acquires_next() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(50., 100.));
    let b = g.add_node(card(300., 100.));
    let c = g.add_node(card(300., 110.));
    g.add_port(Port::new(a, "from", PortDirection::Out));
    let bad = g.add_port(Port::new(b, "wrong", PortDirection::Out).with_side(HandlePosition::Left));
    let good = g.add_port(Port::new(c, "valid", PortDirection::In));
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    let mut host = Host::default();
    host.draw(&mut engine, &store);
    host.dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(pointer(150., 130.)),
    );
    assert_eq!(engine.port_compatibility(&store, bad), Some(false));
    for i in 0..24 {
        let acquire = i % 2 == 0;
        let x = if acquire { 300. } else { 230. };
        let input = allocations(|| {
            host.dispatch(
                &mut engine,
                &mut store,
                CanvasInput::PointerMove(pointer(x, 131.)),
            )
        });
        let draw = allocations(|| host.draw(&mut engine, &store));
        let preview = host.frame.presentation.connection_preview.as_ref().unwrap();
        assert!(preview.path.is_some());
        assert_eq!(
            preview
                .target
                .as_ref()
                .and_then(|(e, _)| e.anchor.port_id()),
            acquire.then_some(good)
        );
        if i >= 8 {
            assert_eq!([input, draw], [0; 2], "connection input/frame");
        }
    }
}
#[test]
fn live_hull_snap_preview_minimap_and_ghost_descriptors() {
    let mut g: Graph = Graph::new();
    let owner = g.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::new(40., 40.), CanvasSize::new(600., 400.)),
        (),
    ));
    let a = g.add_node(card(100., 100.).with_container(owner));
    let b = g.add_node(card(480., 200.).with_container(owner));
    g.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::bezier()));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::spatial_hypertext();
    profile.motion.exit_ghost.enabled = true;
    let mut engine = CanvasEngine::new(profile);
    let mut host = Host::default();
    let panel = ViewRect::new(ViewPoint::new(580., 430.), ViewSize::new(200., 150.));
    engine.set_minimap_override(Some(Some(panel)), None);
    let mut map = MiniMapScene::default();
    host.draw(&mut engine, &store);
    assert!(engine.set_container_hull(owner, Some(HullOptions::new(12., 6.))));
    host.draw(&mut engine, &store);
    host.dispatch(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(pointer(130., 130.)),
    );
    let mut prev = None;
    for i in 0..32 {
        let x = 240. + (i % 8) as f32;
        let input = allocations(|| {
            host.dispatch(
                &mut engine,
                &mut store,
                CanvasInput::PointerMove(pointer(x, 231.)),
            )
        });
        let tick = allocations(|| engine.tick_into(&store, 0.016, &mut host.fx));
        let draw = allocations(|| host.draw(&mut engine, &store));
        let f = &host.frame;
        let mini = allocations(|| {
            build_minimap_scene_into(
                &store,
                engine.view(),
                &f.presentation,
                SIZE,
                f.minimap_projection.unwrap(),
                Default::default(),
                &mut map,
            )
        });
        let left = f.container_hull(owner).unwrap().bounds().left();
        assert_ne!(prev, Some(left));
        prev = Some(left);
        assert!(f.presentation.dragging_nodes.contains(&a));
        assert!(!f.presentation.alignment_guides.is_empty());
        assert!(
            !host.preview.primitives.is_empty(),
            "{:?}",
            f.presentation.drop_preview
        );
        assert!(
            f.edge_plan
                .elevated_edges
                .iter()
                .chain(&f.edge_plan.resting_edges)
                .any(|e| matches!(e.path, EdgePathRef::Dynamic(_)))
        );
        assert!(f.exiting_edges.is_empty());
        if i >= 12 {
            assert_eq!(
                [input, tick, draw, mini],
                [0; 4],
                "drag input tick draw minimap"
            );
        }
    }
}
#[test]
fn fork_underline_and_summary() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(50., 180.));
    let [a, b] = [100., 280.].map(|y| {
        g.add_node(
            card(320., y)
                .with_branch_parent(root, y as i64)
                .with_branch_side(BranchSide::Right),
        )
    });
    g.add_node(card(600., 180.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let store = GraphStore::new(g);
    for fork in [true, false] {
        let mut profile =
            CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine());
        if !fork {
            profile.scene.structural_connectors = StructuralConnectorMode::derived_with_attachment(
                EdgeRoute::Straight,
                BranchAttachment::BottomUnderline {
                    min_depth: 0,
                    inset_px: 0.,
                },
            );
        }
        let mut e = CanvasEngine::new(profile);
        let mut h = Host::default();
        for i in 0..18 {
            let n = allocations(|| h.draw(&mut e, &store));
            let plan = &h.frame.edge_plan;
            assert_eq!(plan.summary_brackets.len(), 1);
            assert!(
                !plan
                    .bracket_path(&plan.summary_brackets[0])
                    .unwrap()
                    .commands
                    .is_empty()
            );
            assert_eq!(plan.resting_edges.len(), 2);
            if fork {
                assert!(!plan.fork_trunks.is_empty());
            } else {
                let edge = &plan.resting_edges[0];
                assert!(
                    plan.paint_segments(edge, e.view()).unwrap().len()
                        > plan.query_segments(edge, e.view()).unwrap().len()
                );
            }
            if i >= 6 {
                assert_eq!(n, 0, "fork {fork}");
            }
        }
    }
}
#[test]
fn pan_changes_visible_set_and_retained_snapshots_do_not_corrupt_hits() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(50., 100.));
    let b = g.add_node(card(420., 100.));
    g.add_node(card(1050., 100.));
    g.add_node(card(1150., 250.));
    g.add_edge(Edge::between_nodes(a, b));
    let store = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let mut h = Host::default();
    assert!(e.profile().motion.exit_ghost.enabled);
    let mut last = None;
    for i in 0..24 {
        let x = if i % 2 == 0 { 0. } else { -400. };
        let n = allocations(|| {
            e.set_viewport_into(
                ViewportTransform::new(CanvasPoint::new(x, 0.), 1.).unwrap(),
                &mut h.fx,
            );
            h.draw(&mut e, &store);
        });
        let visible = h.frame.foreground_nodes.iter().any(|it| it.id == a);
        assert_ne!(last, Some(visible));
        last = Some(visible);
        assert_eq!(h.frame.edge_plan.resting_edges.len(), 1);
        if i >= 8 {
            assert_eq!(n, 0, "pan");
        }
    }
    let before = e.diagnostics();
    let retained = h.frame.hit_plan.clone();
    let mut stale = e.begin_frame(&store, SIZE);
    h.draw(&mut e, &store);
    let after = e.diagnostics();
    assert!(
        after.retained_snapshot_fallbacks > before.retained_snapshot_fallbacks
            && after.geometry_pool_misses > before.geometry_pool_misses
    );
    let rev = h.frame.frame_rev;
    let generation = h.frame.edge_plan.generation();
    let pos = ViewPoint::new(50., 130.);
    assert_eq!(retained.pick(e.view(), &store, pos), HitTarget::Node(b));
    assert_eq!(
        allocations(|| assert_eq!(
            e.finish_frame_into(&store, &mut stale, &[], &mut h.frame),
            FinishFrameStatus::Superseded
        )),
        0
    );
    assert_eq!(rev, h.frame.frame_rev);
    assert_eq!(generation, h.frame.edge_plan.generation());
    assert_eq!(
        h.frame.hit_plan.pick(e.view(), &store, pos),
        HitTarget::Node(b)
    );
}

#[test]
fn measured_zoom_freezes_switches_lod_and_settles() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(node_at(100., 100.));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.scene.compact_zoom = Some(0.97);
    profile.scene.lod_hysteresis = 0.;
    let mut e = CanvasEngine::new(profile);
    let mut h = Host::default();
    let m = NodeMeasurementRef::new(a, CanvasSize::new(100., 60.), PortMeasurementRef::Empty);
    e.begin_frame_into(&store, SIZE, &mut h.mount);
    assert_eq!(
        e.finish_frame_into(&store, &mut h.mount, &[m], &mut h.frame),
        FinishFrameStatus::Accepted
    );
    let mut compact = false;
    let mut full = false;
    let mut frozen = false;
    for i in 0..24 {
        let sign = if i % 2 == 0 { -1. } else { 1. };
        let wheel = WheelSample::new(
            ViewPoint::new(150., 120.),
            ViewDelta::new(0., sign * 100.),
            ModifiersState::default(),
            SIZE,
        )
        .with_source(WheelSource::MouseWheel)
        .with_pre_smoothed(true);
        let input = allocations(|| h.dispatch(&mut e, &mut store, CanvasInput::Wheel(wheel)));
        let draw = allocations(|| h.draw(&mut e, &store));
        let wake = e.pending_viewport_settle_wake().unwrap();
        frozen |= h.frame.foreground_nodes[0].zoom_measurement_frozen;
        let settle = allocations(|| {
            e.on_viewport_settle_timer_elapsed_for_into(wake.generation, &mut h.fx);
            h.draw(&mut e, &store);
        });
        assert!(
            h.fx.events
                .iter()
                .any(|v| matches!(v, CanvasEvent::ViewportSettled(_)))
        );
        assert!(!h.frame.foreground_nodes[0].zoom_measurement_frozen);
        compact |= h.frame.lod == NodeLod::Compact;
        full |= h.frame.lod == NodeLod::Full;
        if i >= 8 {
            assert_eq!([input, draw, settle], [0; 3], "zoom input draw settle");
        }
    }
    assert!(
        compact && full && frozen,
        "compact {compact} full {full} frozen {frozen}"
    );
}

#[test]
fn horizontal_auto_drag_reorders_authored_and_structural_peers_without_allocations() {
    for mixed in [false, true] {
        let mut g: Graph = Graph::new();
        let hub = g.add_node(card(60., 200.));
        let child = g.add_node(card(430., 260.).with_branch_parent(hub, 0));
        let moving = g.add_node(card(530., 80.));
        let strategy = FloatingStrategy::HorizontalAuto;
        let anchor = EdgeAnchor::Floating(strategy);
        let wire = |peer| {
            Edge::with_anchors(hub, anchor, peer, anchor, ())
                .with_kind(EdgeKind::Reference)
                .with_route(EdgeRoute::Straight)
        };
        g.add_edge(wire(moving));
        let mut profile = CanvasProfile::workflow();
        profile.scene.side_anchor_fan_out =
            SideAnchorFanOutPolicy::balanced().with_max_span_ratio(0.45);
        if mixed {
            profile.scene.structural_connectors = StructuralConnectorMode::derived_with_attachment(
                EdgeRoute::Straight,
                BranchAttachment::Floating(strategy),
            );
        } else {
            g.add_edge(wire(child));
        }
        let mut store = GraphStore::new(g);
        let mut e = CanvasEngine::new(profile);
        let mut host = Host::default();
        host.draw(&mut e, &store);
        host.dispatch(
            &mut e,
            &mut store,
            CanvasInput::PointerDown(pointer(570., 110.)),
        );
        for i in 0..80 {
            // Hold each ordering across several rotations of the frame buffers.
            let crossed = (i / 5) % 2 == 0;
            let y = if crossed { 390. } else { 110. } + (i % 5) as f32;
            let n = allocations(|| {
                host.dispatch(
                    &mut e,
                    &mut store,
                    CanvasInput::PointerMove(pointer(590., y)),
                );
                host.draw(&mut e, &store);
            });
            assert!(host.frame.presentation.dragging_nodes.contains(&moving));
            let plan = &host.frame.edge_plan;
            assert_eq!(
                plan.resting_edges
                    .iter()
                    .chain(&plan.elevated_edges)
                    .filter(|edge| matches!(edge.path, EdgePathRef::Dynamic(_)))
                    .count(),
                if crossed { 2 } else { 1 }
            );
            let source_y = |target| {
                let item = plan
                    .resting_edges
                    .iter()
                    .chain(&plan.elevated_edges)
                    .find(|item| item.target == target)
                    .unwrap();
                let PathCommand::MoveTo(start) = plan.path(item, e.view()).unwrap().commands[0]
                else {
                    panic!()
                };
                start.y
            };
            let (a, b) = (source_y(moving), source_y(child));
            assert!(if crossed { a > b } else { a < b });
            if i >= 10 {
                assert_eq!(n, 0, "mixed={mixed} frame={i}");
            }
        }
    }
}
