use super::*;

const SIZE: ViewSize = ViewSize::new(900., 600.);
fn wire(a: NodeId, b: NodeId) -> Edge {
    Edge::with_anchors(
        a,
        EdgeAnchor::side(HandlePosition::Right),
        b,
        EdgeAnchor::side(HandlePosition::Left),
        (),
    )
    .with_route(EdgeRoute::organic_trunk())
}
fn frame(e: &mut CanvasEngine, g: &GraphStore) -> FramePlan {
    let m = e.begin_frame(g, SIZE);
    e.finish_frame(g, m, [])
}

#[test]
fn same_side_and_perpendicular_controls_stay_ordered_on_every_axis() {
    use HandlePosition::*;
    for (side, normal, u) in [
        (Right, Top, CanvasPoint::new(1., 0.)),
        (Left, Bottom, CanvasPoint::new(-1., 0.)),
        (Bottom, Right, CanvasPoint::new(0., 1.)),
        (Top, Left, CanvasPoint::new(0., -1.)),
    ] {
        let v = CanvasPoint::new(-u.y, u.x);
        for dx in [-130., 40., 130.] {
            for position in [side, normal, normal.opposite()] {
                let ends = EdgePosition {
                    source: EdgeEndpointPosition {
                        point: CanvasPoint::default(),
                        position: side,
                    },
                    target: EdgeEndpointPosition {
                        point: u.scale(dx) + v.scale(75.),
                        position,
                    },
                };
                for route in [EdgeRoute::organic_trunk(), EdgeRoute::mindmap_branch()] {
                    let path = resolve_edge_path(route, ends).unwrap();
                    let shared =
                        route == EdgeRoute::organic_trunk() && side != position && dx >= 40.;
                    assert_eq!(path.commands.len(), if shared { 3 } else { 2 });
                    let PathCommand::CubicTo {
                        control1,
                        control2,
                        to,
                    } = *path.commands.last().unwrap()
                    else {
                        panic!()
                    };
                    let along = |p: CanvasPoint| (p.x * u.x + p.y * u.y) * dx.signum();
                    let start = if shared { 24. } else { 0. };
                    assert!(
                        start <= along(control1)
                            && along(control1) <= along(control2)
                            && along(control2) <= along(to)
                    );
                    assert!(
                        along(control1) - start + control2.distance_to(to)
                            <= dx.abs() - start + 1e-4
                    );
                }
            }
        }
    }
}
#[test]
fn zero_forward_parallel_lanes_still_separate() {
    for dx in [0., 0.00001] {
        let ends = EdgePosition {
            source: EdgeEndpointPosition {
                point: CanvasPoint::default(),
                position: HandlePosition::Right,
            },
            target: EdgeEndpointPosition {
                point: CanvasPoint::new(dx, 200.),
                position: HandlePosition::Left,
            },
        };
        for route in [EdgeRoute::organic_trunk(), EdgeRoute::mindmap_branch()] {
            let [a, b] = [-12., 12.].map(|offset| {
                resolve_edge_path_ex(route, ends, &[], offset)
                    .unwrap()
                    .label
                    .point
            });
            assert!((a.x - b.x).abs() > 23.99);
        }
    }
}

#[test]
fn coaxial_and_nearly_parallel_knobs_pick_their_own_edges_in_both_plans() {
    for shift in [0., 2.] {
        let mut graph: Graph = Graph::new();
        let root = graph.add_node(card(20., 160.));
        let ids = [0., 1., 2.].map(|i| {
            let b = graph.add_node(card(400. + i * 120., 160. + i * shift));
            graph.add_edge(wire(root, b))
        });
        let mut store = GraphStore::new(graph);
        let mut profile = CanvasProfile::default();
        profile.scene.handle_hit_radius_px = 12.;
        let mut e = CanvasEngine::new(profile);
        e.sync(&store);
        let mut selection = Selection::default();
        selection.edges.extend(ids);
        e.set_selection(&store, selection);
        let pointer = PointerSample::new(
            ViewPoint::new(5., 5.),
            PointerButton::Left,
            Default::default(),
            SIZE,
            1.,
            1,
        );
        e.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer),
            Default::default(),
        );
        let deferred = e.hit_plan().unwrap().clone();
        let f = frame(&mut e, &store);
        let knobs: Vec<_> = f
            .reconnect_knobs()
            .iter()
            .filter(|k| k.endpoint == EdgeEndpoint::Source)
            .collect();
        assert_eq!(knobs.len(), ids.len());
        for (i, k) in knobs.iter().enumerate() {
            assert!(k.screen_pos.distance_to(ViewPoint::new(124., 180.)) >= 18.);
            for other in &knobs[..i] {
                assert!(other.screen_pos.distance_to(k.screen_pos) > 24.);
            }
            for hit in [&deferred, &f.hit_plan] {
                assert_eq!(
                    hit.pick(e.view(), &store, k.screen_pos),
                    HitTarget::Reconnect(k.edge, EdgeEndpoint::Source)
                );
            }
        }
    }
}

#[test]
fn fanned_outline_target_above_parent_drops_the_rail() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(0., 100.).with_branch_layout(BranchLayoutMode::IndentOutline));
    let child = g.add_node(card(60., 121.).with_branch_parent(root, 0));
    let other = g.add_node(card(0., 350.));
    g.add_edge(wire(other, child).with_route(EdgeRoute::Straight));
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::mindmap_branch()));
    view.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
    view.sync_graph(&g);
    view.refresh_routes(&g);
    let r = view.structural_route(child).unwrap();
    assert!(r.endpoints.target.point.y < 140.);
    assert!(r.trunk_segment.is_none());
    assert_eq!(
        r.path.commands[0],
        PathCommand::MoveTo(r.endpoints.source.point)
    );
}

#[test]
fn atomic_replacement_keeps_the_departing_leg_in_a_one_ghost_budget() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(20., 160.));
    let b = g.add_node(card(340., 160.));
    let old = g.add_edge(wire(a, b));
    let mut store = GraphStore::new(g);
    let mut profile = CanvasProfile::default();
    profile.motion.exit_ghost.enabled = true;
    profile.motion.exit_ghost.max_ghosts = 1;
    let mut e = CanvasEngine::new(profile);
    let old_key = frame(&mut e, &store).edge_plan.shared_trunks[0].group;
    let new = store
        .transaction(|tx| {
            tx.disconnect(old)?;
            tx.add_edge(wire(a, b))
        })
        .unwrap();
    assert_ne!(old, new);
    e.sync(&store);
    let f = frame(&mut e, &store);
    assert_eq!(f.edge_plan.shared_trunks[0].group, old_key);
    assert!(f.exiting_trunks.is_empty());
    assert_eq!(f.exiting_edges.len(), 1);
    assert_eq!(f.exiting_edges[0].view_edge, ViewEdgeId::Authored(old));
}

fn style() -> EdgeStyle<u8> {
    EdgeStyle::new()
        .with_color(5)
        .with_marker_scale(1.5)
        .with_dash(8., 4.)
        .with_animated(true)
        .with_speed(23.)
}
fn resolve(input: EdgeInkInput<u8>) -> ResolvedEdgeInk<u8> {
    resolve_edge_ink(input, &EdgeInkPalette::new(0, 1), |c, _| c, |_| true).unwrap()
}
#[test]
fn zoom_lod_marker_and_animation_consensus_survive_until_exit() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(20., 150.));
    let ids = [40., 260.].map(|y| {
        let b = g.add_node(card(400., y));
        g.add_edge(wire(a, b).with_source_marker(EdgeMarkerKind::Arrow))
    });
    let from = g.add_node(card(72., 0.));
    let to = g.add_node(card(72., 300.));
    let crossing = g.add_edge(
        Edge::with_anchors(
            from,
            EdgeAnchor::side(HandlePosition::Bottom),
            to,
            EdgeAnchor::side(HandlePosition::Top),
            (),
        )
        .with_route(EdgeRoute::Straight),
    );
    let mut profile = CanvasProfile::default();
    profile.motion.exit_ghost.enabled = true;
    profile.scene.edge_lod_policy = EdgeLodPolicy::adaptive();
    profile.scene.edge_crossings = EdgeCrossingPolicy::Gap {
        width_px: 6.,
        max_crossings: 8,
    };
    let mut store = GraphStore::new(g);
    let mut e = CanvasEngine::new(profile);
    e.sync(&store);
    let mut selection = Selection::default();
    selection.edges.insert(crossing);
    e.set_selection(&store, selection.clone());
    e.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.2).unwrap());
    let f = frame(&mut e, &store);
    let plan = &f.edge_plan;
    let t = &plan.shared_trunks[0];
    assert!(t.all_simplified);
    assert!(plan.trunk_crossing_gaps(t).is_empty());
    let mut groups = TrunkStyleAccumulator::new();
    for leg in &plan.resting_edges {
        groups.record_edge_item(leg, style(), 1, 2.);
    }
    let simple = resolve(groups.resolve(t, EdgeStyle::new(), 0.2, 2.));
    assert!(simple.simplified_lod && !simple.moving && simple.dash.is_none());
    selection.edges.insert(ids[0]);
    e.set_selection(&store, selection);
    let f = frame(&mut e, &store);
    let plan = &f.edge_plan;
    let t = &plan.shared_trunks[0];
    assert!(!t.all_simplified);
    assert_eq!(plan.trunk_crossing_gaps(t).len(), 1);
    let input = groups.resolve(t, EdgeStyle::new(), 0.2, 2.);
    let live = resolve(input.with_motion(false, 0.5));
    assert_eq!(live.marker_scale, 1.5);
    assert!(live.moving);
    assert_eq!(live.phase_px, 11.5);
    assert!(!resolve(input.with_motion(true, 0.5)).moving);
    let custom = EdgeStyle::new().with_speed(-3.).with_marker_scale(2.5);
    let over = resolve(groups.resolve(t, custom, 0.2, 2.).with_motion(false, 0.5));
    assert_eq!(over.marker_scale, 2.5);
    assert_eq!(over.phase_px, -1.5);
    store.delete([], ids);
    e.sync(&store);
    let gone = frame(&mut e, &store);
    groups.retain_frame_exits(&gone);
    for item in &gone.exiting_edges {
        let input = groups.exiting_edge_input(item, EdgeStyle::new().with_solid(), 0.2, 2.);
        assert_eq!(EdgeStyleTarget::ExitingEdge { item }.role(), input.role);
        assert_eq!(input.style.color, Some(5));
        assert_eq!(input.style.dash, Some(None));
    }
    let ghost = &gone.exiting_trunks[0];
    for all_dimmed in [true, false] {
        let mut item = *ghost;
        item.trunk.all_dimmed = all_dimmed;
        let input = groups.exiting_trunk_input(&item, EdgeStyle::new().with_color(7), 0.2, 2.);
        assert_eq!(
            EdgeStyleTarget::ExitingTrunk { item: &item }.role(),
            input.role
        );
        assert_eq!(input.style.marker_scale, Some(2.5));
        assert_eq!(input.style.color, Some(7));
    }
    let exit = resolve(groups.exiting_input(ghost, 0.2, 2.));
    assert_eq!(exit.marker_scale, 2.5);
    assert!(!exit.moving);
    let mut simple_ghost = *ghost;
    simple_ghost.trunk.all_simplified = true;
    assert!(resolve(groups.exiting_input(&simple_ghost, 0.2, 2.)).simplified_lod);
    groups.clear();
    groups.record(t.group, style(), 1, 2.);
    groups.record(
        t.group,
        style()
            .with_speed(4.)
            .with_animated(false)
            .with_marker_scale(2.),
        1,
        2.,
    );
    let mixed = groups.base(t.group);
    assert_eq!(
        (mixed.marker_scale, mixed.animated, mixed.speed),
        (None, None, None)
    );
}

#[test]
fn short_stem_preserves_one_marker_and_carries_only_excess_clearance() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(20., 100.));
    let b = g.add_node(card(340., 100.));
    let id = g.add_edge(wire(root, b).with_source_marker(EdgeMarkerKind::Arrow));
    let mut view = CanvasView::new();
    view.sync_graph(&g);
    let plan = view.build_edge_paint_plan_for_edges(&g, &Default::default(), &[id]);
    let t = &plan.shared_trunks[0];
    let leg = &plan.resting_edges[0];
    let mut scratch = StrokeWalkScratch::default();
    for inset in [4., 15., 24., 42.] {
        let mut groups = TrunkStyleAccumulator::new();
        groups.record_edge_item(
            leg,
            EdgeStyle::new().with_endpoint_backoff(inset, 0.),
            1,
            2.,
        );
        let mut stem = resolve(groups.resolve(t, EdgeStyle::new(), 1., 2.));
        groups.finish_stem(t, &mut stem);
        let prepared = prepare_edge_stroke_into(
            plan.trunk_commands(t).unwrap(),
            ViewportTransform::default(),
            &[],
            &[],
            stem.stroke_prepare_options(),
            &mut scratch,
        )
        .unwrap();
        let marker = prepared.marker_poses[0].unwrap();
        assert_eq!(marker.tip.x, if inset == 4. { 104. } else { 100. });
        assert!(!prepared.interval.shaft.is_empty());
        let mut leg_ink = resolve(EdgeInkInput::from_edge_item(
            leg,
            &Default::default(),
            EdgeStyle::new(),
            1.,
            2.,
        ));
        groups.join_leg(leg, &mut leg_ink);
        assert_eq!(leg_ink.source_marker, EdgeMarkerKind::None);
        assert_eq!(
            leg_ink.source_backoff_px,
            (inset + marker.metrics.length_px - 24.).max(0.)
        );
    }
}

#[test]
fn translucent_svg_respects_intervening_and_elevated_edges() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(20., 180.));
    let ids = [0, 1, 2, 3, 4].map(|i| {
        let child = g.add_node(card(440., i as f32 * 75.));
        let route = if i % 2 == 0 {
            EdgeRoute::organic_trunk()
        } else {
            EdgeRoute::Straight
        };
        g.add_edge(wire(a, child).with_route(route).with_z_index(i))
    });
    let mut view = CanvasView::new();
    view.sync_graph(&g);
    view.selection_mut().edges.insert(ids[0]);
    let svg = export_svg_with(
        &g,
        &view,
        &SvgExportOptions::new(),
        &SvgExportCallbacks::new().with_edge_style(&|_| SvgEdgeStyle::new().with_opacity(0.5)),
    );
    let positions = ids.map(|e| svg.find(&format!(r#"data-edge="{e}""#)).unwrap());
    assert!(positions[1..].is_sorted());
    assert!(positions[0] > positions[4]);
}

#[test]
fn structural_knobs_advance_and_hide_when_short_siblings_have_no_room() {
    for forward in [16., 210.] {
        let mut g: Graph = Graph::new();
        let root = g.add_node(card(20., 160.));
        let children = [0, 1, 2].map(|i| {
            g.add_node(
                card(124. + forward, 160.)
                    .with_branch_parent(root, i)
                    .with_branch_side(BranchSide::Right),
            )
        });
        let store = GraphStore::new(g);
        let mut p = CanvasProfile::mindmap_derived();
        p.scene.structural_connectors =
            StructuralConnectorMode::derived(EdgeRoute::organic_trunk());
        let mut e = CanvasEngine::new(p);
        e.sync(&store);
        let mut selection = Selection::default();
        selection.structural_branches.extend(children);
        e.set_selection(&store, selection);
        let f = frame(&mut e, &store);
        let knobs = f.branch_reconnect_knobs();
        assert_eq!(knobs.len(), if forward < 20. { 1 } else { 3 });
        for &(child, pos) in knobs {
            assert_eq!(
                f.hit_plan.pick_detail(e.view(), &store, pos).part,
                CanvasPart::BranchReconnectKnob(child)
            );
        }
    }
}

#[test]
fn resting_junction_clamps_before_join_for_every_structural_scale() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(20., 100.));
    g.add_node(card(340., 100.).with_branch_parent(root, 0));
    g.add_node(card(340., 200.).with_branch_parent(root, 1));
    let mut profile = CanvasProfile::default();
    profile.scene.structural_connectors =
        StructuralConnectorMode::derived(EdgeRoute::organic_trunk());
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    let f = frame(&mut engine, &store);
    let t = &f.edge_plan.shared_trunks[0];
    for structural in [0.25, 1., 0.01, 10.] {
        let mode = EdgeEmphasisMode::Custom(EdgeEmphasisScale {
            structural,
            ..Default::default()
        });
        for width in [2., MAX_STROKE_WIDTH_PX] {
            let mut groups = TrunkStyleAccumulator::new();
            let style = EdgeStyle::new().with_taper(width, 1.);
            let input = groups.resolve(t, style, 1., width).with_emphasis_mode(mode);
            assert_eq!(EdgeStyleTarget::from_trunk(t).role(), input.role);
            let mut stem = resolve(input);
            assert_eq!(
                stem.resting_width_px,
                (width * structural).clamp(1., MAX_STROKE_WIDTH_PX)
            );
            assert_eq!(
                stem.resting_end_width_px,
                structural.clamp(1., MAX_STROKE_WIDTH_PX)
            );
            groups.finish_stem(t, &mut stem);
            let leg = &f.edge_plan.resting_edges[0];
            let input = EdgeInkInput::from_edge_item(leg, &f.presentation, style, 1., width)
                .with_emphasis_mode(mode);
            assert_eq!(
                EdgeStyleTarget::from_edge_item(leg, &f.presentation).role(),
                input.role
            );
            let mut ink = resolve(input);
            groups.join_leg(leg, &mut ink);
            assert!(ink.shared_leg);
            assert_eq!(stem.end_width_px, ink.width_at(0.));
        }
    }
}
