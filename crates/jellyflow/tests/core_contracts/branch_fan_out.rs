use super::*;
fn derived(attachment: BranchAttachment) -> StructuralConnectorMode {
    StructuralConnectorMode::derived_with_attachment(EdgeRoute::Straight, attachment)
}
fn reference(a: NodeId, b: NodeId, strategy: FloatingStrategy) -> Edge {
    let anchor = EdgeAnchor::Floating(strategy);
    Edge::with_anchors(a, anchor, b, anchor, ())
        .with_kind(EdgeKind::Reference)
        .with_route(EdgeRoute::Straight)
}
fn start(plan: &EdgePaintPlan, view: &CanvasView, id: ViewEdgeId) -> CanvasPoint {
    let item = plan
        .resting_edges
        .iter()
        .chain(&plan.elevated_edges)
        .find(|item| item.view_edge == id)
        .unwrap();
    let PathCommand::MoveTo(p) = plan.path(item, view).unwrap().commands[0] else {
        panic!("missing start")
    };
    p
}

#[test]
fn auto_axes_spread_symmetrically_and_follow_live_order() {
    for strategy in [
        FloatingStrategy::HorizontalAuto,
        FloatingStrategy::VerticalAuto,
    ] {
        let horizontal = strategy == FloatingStrategy::HorizontalAuto;
        let point = |normal, tangent| {
            if horizontal {
                p(normal, tangent)
            } else {
                p(tangent, normal)
            }
        };
        let along = |p: CanvasPoint| if horizontal { p.y } else { p.x };
        for structural in [false, true] {
            let mut g: Graph = Graph::new();
            let hub = g.add_node(node(100., 100.));
            let ids = [10, 80, 150, 220, 290].map(|t| {
                let pos = point(520., t as f32);
                let peer = g.add_node(node(pos.x, pos.y).with_branch_parent(hub, t));
                let id = if structural {
                    ViewEdgeId::Structural(peer)
                } else {
                    ViewEdgeId::Authored(g.add_edge(reference(hub, peer, strategy)))
                };
                (peer, id)
            });
            let mut view = CanvasView::new();
            if structural {
                view.set_structural_connectors(derived(BranchAttachment::Floating(strategy)));
            }
            view.sync_graph(&g);
            let balanced = SideAnchorFanOutPolicy::balanced();
            for (policy, span) in [
                (balanced, 72.),
                (balanced.with_max_span_ratio(0.45), 45.),
                (balanced.with_max_span_ratio(f32::NAN), 72.),
            ] {
                view.set_side_anchor_fan_out(policy);
                view.refresh_routes(&g);
                let resting = ids.map(|(_, id)| {
                    along(match id {
                        ViewEdgeId::Authored(edge) => {
                            view.edge_route(edge).unwrap().endpoints.source.point
                        }
                        ViewEdgeId::Structural(child) => {
                            view.structural_route(child).unwrap().endpoints.source.point
                        }
                    })
                });
                for (i, y) in resting.iter().enumerate() {
                    assert!((y - (150. + (i as f32 - 2.) * span / 4.)).abs() < 1e-4);
                }
                let mut live = InteractionPresentation::default();
                live.dragging_nodes.insert(ids[0].0);
                live.drag_delta = point(0., 360.);
                let plan = view.build_edge_paint_plan(&g, ViewSize::new(800., 800.), &live);
                for (i, (_, id)) in ids.iter().enumerate() {
                    assert_eq!(along(start(&plan, &view, *id)), resting[(i + 4) % 5]);
                }
            }
        }
    }
}

#[test]
fn live_reference_and_branch_each_displace_the_stationary_peer() {
    let mut g: Graph = Graph::new();
    let hub = g.add_node(node(10., 200.));
    let child = g.add_node(node(480., 100.).with_branch_parent(hub, 0));
    let peer = g.add_node(node(480., 300.));
    let wire = g.add_edge(reference(hub, peer, FloatingStrategy::HorizontalAuto));
    let mut v = CanvasView::new();
    v.set_structural_connectors(derived(BranchAttachment::Floating(
        FloatingStrategy::HorizontalAuto,
    )));
    v.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
    v.sync_graph(&g);
    for (id, dy) in [(child, 300.), (peer, -300.)] {
        let mut live = InteractionPresentation::default();
        live.dragging_nodes.insert(id);
        live.drag_delta = p(0., dy);
        let plan = v.build_edge_paint_plan(&g, ViewSize::new(800., 700.), &live);
        assert_eq!(start(&plan, &v, ViewEdgeId::Authored(wire)).y, 241.);
        assert_eq!(start(&plan, &v, ViewEdgeId::Structural(child)).y, 259.);
        assert_eq!(
            v.structural_route(child).unwrap().endpoints.source.point.y,
            241.
        );
    }
}

#[test]
fn mixed_incidence_tracks_deltas_proxies_and_measurements_like_a_cold_view() {
    let mut g: Graph = Graph::new();
    let hub = g.add_node(Node::new("hub", p(20., 160.), ()));
    let a = g.add_node(node(430., 20.).with_branch_parent(hub, 0));
    let b = g.add_node(node(430., 240.).with_branch_parent(hub, 1));
    let leaf = g.add_node(node(660., 350.).with_branch_parent(b, 0));
    g.add_edge(reference(hub, b, FloatingStrategy::HorizontalAuto).with_kind(EdgeKind::Structural));
    let mode = derived(BranchAttachment::Floating(FloatingStrategy::HorizontalAuto));
    let policy = SideAnchorFanOutPolicy::balanced();
    let mut v = CanvasView::new();
    v.set_side_anchor_fan_out(policy);
    v.set_structural_connectors(mode);
    v.sync_graph(&g);
    let check = |v: &mut CanvasView,
                 g: &Graph,
                 policy,
                 fold,
                 measurement: Option<CanvasRect>,
                 pos: Option<CanvasPoint>| {
        let mut cold = CanvasView::new();
        cold.set_structural_connectors(v.structural_connectors());
        cold.set_side_anchor_fan_out(policy);
        cold.sync_graph(g);
        cold.set_view_collapsed(g, b, fold);
        if let Some(rect) = measurement {
            cold.set_node_geometry(g, hub, rect, None, MeasurementKind::Canonical);
        }
        if let Some(pos) = pos {
            cold.set_view_layout_overrides(hub, [(a, pos)]);
        }
        v.refresh_routes(g);
        cold.refresh_routes(g);
        for &id in g.nodes.keys() {
            assert_eq!(v.structural_route(id), cold.structural_route(id));
        }
        for &id in g.edges.keys() {
            assert_eq!(v.edge_route(id), cold.edge_route(id));
        }
        let paint = |view: &mut CanvasView| {
            view.build_edge_paint_plan(g, ViewSize::new(900., 800.), &Default::default())
        };
        assert_eq!(paint(v), paint(&mut cold));
    };
    check(&mut v, &g, policy, None, None, None);
    let same = g.add_edge(reference(hub, a, FloatingStrategy::HorizontalAuto));
    let mut delta = GraphDelta::default();
    delta.added_edges.push(same);
    v.sync_delta(&g, &delta);
    check(&mut v, &g, policy, None, None, None);
    let branch = v.structural_route(a).unwrap().endpoints;
    let edge = v.edge_route(same).unwrap().endpoints;
    assert_ne!(edge.source.point, branch.source.point);
    assert_ne!(edge.target.point, branch.target.point);
    g.remove_edge(same);
    let mut delta = GraphDelta::default();
    delta.removed_edges.push(same);
    v.sync_delta(&g, &delta);
    check(&mut v, &g, policy, None, None, None);
    let wire = g.add_edge(reference(hub, leaf, FloatingStrategy::HorizontalAuto));
    let mut delta = GraphDelta::default();
    delta.added_edges.push(wire);
    v.sync_delta(&g, &delta);
    check(&mut v, &g, policy, None, None, None);
    for fold in [Some(true), None] {
        v.set_view_collapsed(&g, b, fold);
        assert_eq!(v.is_edge_proxied(wire), fold.is_some());
        check(&mut v, &g, policy, fold, None, None);
    }
    for parent in [b, hub] {
        g.nodes.get_mut(&a).unwrap().branch_parent = Some(parent);
        let mut delta = GraphDelta::default();
        delta.hierarchy_changed = true;
        delta.dirty_nodes.push(a);
        v.sync_delta(&g, &delta);
        check(&mut v, &g, policy, None, None, None);
    }
    for policy in [SideAnchorFanOutPolicy::Off, policy] {
        v.set_side_anchor_fan_out(policy);
        check(&mut v, &g, policy, None, None, None);
    }
    for m in [StructuralConnectorMode::ExplicitEdges, mode] {
        v.set_structural_connectors(m);
        check(&mut v, &g, policy, None, None, None);
    }
    let rect = CanvasRect::new(p(20., 160.), CanvasSize::new(120., 38.));
    assert!(v.set_node_geometry(&g, hub, rect, None, MeasurementKind::Canonical));
    check(&mut v, &g, policy, None, Some(rect), None);
    let pos = p(450., 470.);
    v.set_view_layout_overrides(hub, [(a, pos)]);
    check(&mut v, &g, policy, None, Some(rect), Some(pos));
}

#[test]
fn nested_radial_inherits_tree_axis_and_ancestor_wing() {
    use HandlePosition::*;
    for (layout, expected) in [
        (BranchLayoutMode::TopDown, Bottom),
        (BranchLayoutMode::Bilateral, Left),
    ] {
        let mut g: Graph = Graph::new();
        let root = g.add_node(node(640., 80.).with_branch_layout(layout));
        let a = g.add_node(
            node(440., 180.)
                .with_branch_parent(root, 0)
                .with_branch_side(BranchSide::Left),
        );
        let b = g.add_node(
            node(240., 280.)
                .with_branch_parent(a, 0)
                .with_branch_side(BranchSide::Right)
                .with_branch_layout(BranchLayoutMode::Radial),
        );
        let c = g.add_node(
            node(40., 380.)
                .with_branch_parent(b, 0)
                .with_branch_side(BranchSide::Right),
        );
        let mut v = CanvasView::new();
        v.set_structural_connectors(derived(BranchAttachment::SideCenter));
        v.sync_graph(&g);
        for child in [b, c] {
            let ends = v.structural_route(child).unwrap().endpoints;
            assert_eq!(
                (ends.source.position, ends.target.position),
                (expected, expected.opposite())
            );
        }
    }
}

#[test]
fn outline_handles_and_node_topology_follow_visible_tree() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(node(80., 60.).with_branch_layout(BranchLayoutMode::IndentOutline));
    let a = g.add_node(node(180., 240.).with_branch_parent(root, 0));
    let b = g.add_node(node(180., 400.).with_branch_parent(root, 1));
    let c = g.add_node(node(330., 360.).with_branch_parent(a, 0));
    let summary =
        g.add_node(node(530., 280.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let free = g.add_node(node(650., 60.));
    for mut profile in [CanvasProfile::mindmap(), CanvasProfile::mindmap_derived()] {
        profile.connection.small_card_retreat_extent_px = 0.;
        profile.connection.node_connect_handle_visibility =
            NodeConnectHandleVisibility::HoveredOrSelected;
        let mut e = CanvasEngine::new(profile);
        e.select_node(&g, Some(root));
        let f = frame(&mut e, &g);
        let has = |side| f.connect_handles().iter().any(|h| h.side == side);
        assert!(has(HandlePosition::Right) && !has(HandlePosition::Bottom));
        for (id, depth, branch) in [
            (root, Some(0), None),
            (a, Some(1), Some(a)),
            (c, Some(2), Some(a)),
            (summary, Some(0), Some(summary)),
            (free, None, None),
        ] {
            let item = f.foreground_nodes.iter().find(|n| n.id == id).unwrap();
            assert_eq!((item.branch_depth, item.root_branch), (depth, branch));
        }
    }
}

#[test]
fn invalid_underline_is_rejected_and_forks_require_compatible_normals() {
    let invalid = BranchAttachment::BottomUnderline {
        baseline_ratio: None,
        min_depth: 0,
        inset_px: f32::NAN,
    };
    let mut v = CanvasView::new();
    v.set_structural_connectors(derived(invalid));
    assert_eq!(
        v.structural_connectors(),
        StructuralConnectorMode::ExplicitEdges
    );
    let mut g: Graph = Graph::new();
    let root = g.add_node(node(50., 200.));
    let [horizontal, vertical, ray, bad] = [
        BranchAttachment::Floating(FloatingStrategy::HorizontalAuto),
        BranchAttachment::Floating(FloatingStrategy::VerticalAuto),
        BranchAttachment::Floating(FloatingStrategy::RectIntersection),
        invalid,
    ]
    .map(|attachment| {
        g.add_node(
            node(480., 80.)
                .with_branch_parent(root, 0)
                .with_branch_connector(BranchConnectorStyle::new().with_attachment(attachment)),
        )
    });
    v.set_structural_connectors(StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::fork_spine(),
        BranchAttachment::Floating(FloatingStrategy::HorizontalAuto),
    ));
    v.sync_graph(&g);
    assert!(
        v.structural_route(horizontal)
            .unwrap()
            .trunk_segment
            .is_some()
    );
    for child in [vertical, ray] {
        assert!(v.structural_route(child).unwrap().trunk_segment.is_none());
    }
    assert!(v.structural_route(bad).is_none());
}

#[test]
fn legacy_peer_policy_defaults_to_uncapped_spacing() {
    let policy: SideAnchorFanOutPolicy = serde_json::from_str(
        r#"{"kind":"spread_peers","corner_inset":0.14,"preferred_spacing":18.0}"#,
    )
    .unwrap();
    assert_eq!(policy, SideAnchorFanOutPolicy::balanced());
}

#[test]
fn forks_need_forward_clearance_before_leaving_the_fan() {
    use HandlePosition::*;
    for (mode, side) in [
        (BranchLayoutMode::Right, Right),
        (BranchLayoutMode::Left, Left),
        (BranchLayoutMode::TopDown, Bottom),
        (BranchLayoutMode::BottomUp, Top),
    ] {
        for gap in [20., 40., 60.] {
            let mut g: Graph = Graph::new();
            let hub = g.add_node(node(300., 300.).with_branch_layout(mode));
            let offset = 100. + gap;
            let child = |t| {
                let (x, y) = match side {
                    Right => (offset, t),
                    Left => (-offset, t),
                    Bottom => (t, offset),
                    Top => (t, -offset),
                };
                node(300. + x, 300. + y)
            };
            let fork = EdgeRoute::ForkSpine {
                spine_offset: 40.,
                border_radius: 5.,
            };
            let branch = g.add_node(child(-70.).with_branch_parent(hub, 0));
            let peer = g.add_node(child(70.));
            let wire = g.add_edge(
                Edge::with_anchors(
                    hub,
                    EdgeAnchor::side(side),
                    peer,
                    EdgeAnchor::side(side.opposite()),
                    (),
                )
                .with_kind(EdgeKind::Reference)
                .with_route(fork),
            );
            let mut view = CanvasView::new();
            view.set_structural_connectors(StructuralConnectorMode::derived(fork));
            view.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
            view.sync_graph(&g);
            view.refresh_routes(&g);
            let structural = view.structural_route(branch).unwrap();
            let authored = view.edge_route(wire).unwrap();
            let center = view
                .node_rect(&g, hub)
                .unwrap()
                .side_anchor(side, 0.5)
                .unwrap();
            for (stem, start) in [
                (structural.trunk_segment, structural.endpoints.source),
                (authored.trunk_segment, authored.endpoints.source),
            ] {
                assert_eq!(stem.is_some(), gap > 40., "{mode:?} {gap}");
                assert_eq!(start.point == center, gap > 40., "{mode:?} {gap}");
            }
        }
    }
}

#[test]
fn route_override_fan_matches_a_cold_view_in_both_directions() {
    let fork = EdgeRoute::fork_spine();
    for plain in [EdgeRoute::Straight, EdgeRoute::bezier()] {
        for (original, temporary) in [(plain, fork), (fork, plain)] {
            let mut g: Graph = Graph::new();
            let root = g.add_node(node(50., 200.));
            let a = g.add_node(node(480., 60.));
            let b = g.add_node(node(480., 320.));
            let wire = |id| reference(root, id, FloatingStrategy::HorizontalAuto);
            let edge = g.add_edge(wire(a).with_route(original));
            g.add_edge(wire(b));
            let build = |graph: &Graph| {
                let mut v = CanvasView::new();
                v.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
                v.sync_graph(graph);
                v.refresh_routes(graph);
                v
            };
            let view = build(&g);
            let preview = view
                .resolve_edge_with_route(&g, &g.edge(edge).unwrap(), temporary)
                .unwrap();
            g.edges.get_mut(&edge).unwrap().route = temporary;
            let cold = build(&g);
            assert_eq!(&preview, cold.edge_route(edge).unwrap());
            assert_ne!(
                preview.endpoints.source,
                view.edge_route(edge).unwrap().endpoints.source
            );
        }
    }
}

#[test]
fn reconnect_tracks_pointer_side_and_angle_at_the_child() {
    for horizontal in [true, false] {
        let point = |x, y| if horizontal { p(x, y) } else { p(y, x) };
        let strategy = if horizontal {
            FloatingStrategy::HorizontalAuto
        } else {
            FloatingStrategy::VerticalAuto
        };
        let mut g: Graph = Graph::new();
        let parent = g.add_node(node(20., 20.));
        let child = g.add_node(node(300., 300.).with_branch_parent(parent, 0));
        let peer_pos = point(600., 300.);
        let peer = g.add_node(node(peer_pos.x, peer_pos.y));
        g.add_edge(reference(peer, child, strategy));
        let mut view = CanvasView::new();
        view.set_structural_connectors(derived(BranchAttachment::Floating(strategy)));
        view.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
        view.sync_graph(&g);
        for (pointer, end) in [
            (point(200., 350.), point(300., 350.)),
            (point(570., 220.), point(400., 341.)),
            (point(570., 480.), point(400., 359.)),
        ] {
            let mut live = InteractionPresentation::default();
            live.branch_reconnect = Some((child, pointer));
            let plan = view.build_edge_paint_plan(&g, ViewSize::new(800., 800.), &live);
            let item = plan
                .resting_edges
                .iter()
                .chain(&plan.elevated_edges)
                .find(|item| item.view_edge == ViewEdgeId::Structural(child))
                .unwrap();
            let path = plan.path(item, &view).unwrap();
            assert_eq!(path.commands[0], PathCommand::MoveTo(pointer));
            assert_eq!(path.commands.last(), Some(&PathCommand::LineTo(end)));
        }
    }
}

#[test]
fn reconnect_moves_ray_intersections_but_keeps_fixed_attachments() {
    let mut g: Graph = Graph::new();
    let parent = g.add_node(node(20., 300.).with_branch_layout(BranchLayoutMode::Right));
    let child = g.add_node(node(300., 300.).with_branch_parent(parent, 0));
    let mut view = CanvasView::new();
    let mut live = InteractionPresentation::default();
    live.branch_reconnect = Some((child, p(500., 275.)));
    for (attachment, end) in [
        (
            BranchAttachment::Floating(FloatingStrategy::RectIntersection),
            p(400., 325.),
        ),
        (BranchAttachment::SideCenter, p(300., 350.)),
        (BranchAttachment::bottom_underline(1), p(300., 400.)),
    ] {
        view.set_structural_connectors(derived(attachment));
        view.sync_graph(&g);
        let plan = view.build_edge_paint_plan(&g, ViewSize::new(800., 800.), &live);
        let item = plan
            .resting_edges
            .iter()
            .chain(&plan.elevated_edges)
            .next()
            .unwrap();
        let path = plan.path(item, &view).unwrap();
        assert_eq!(path.commands[1], PathCommand::LineTo(end));
    }
}

#[test]
fn invalid_attachment_preserves_last_mode_and_allows_orientation_changes() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(node(20., 20.));
    let child = g.add_node(node(300., 300.).with_branch_parent(root, 0));
    for inset_px in [f32::NAN, -1.] {
        let mut profile = CanvasProfile::mindmap_derived();
        let invalid = derived(BranchAttachment::BottomUnderline {
            baseline_ratio: None,
            min_depth: 0,
            inset_px,
        });
        profile.scene.structural_connectors = invalid;
        let mut e = CanvasEngine::new(profile);
        let check = |e: &CanvasEngine, expected| {
            assert_eq!(e.profile().scene.structural_connectors, expected);
            assert_eq!(e.view().structural_connectors(), expected);
        };
        check(&e, StructuralConnectorMode::ExplicitEdges);
        let valid = derived(BranchAttachment::SideCenter);
        let mut scene = profile.scene;
        scene.structural_connectors = valid;
        e.set_scene_settings(scene);
        profile.drop.orientation = BranchLayoutMode::Right;
        e.set_profile(profile);
        check(&e, valid);
        frame(&mut e, &g);
        assert_eq!(
            e.view()
                .structural_route(child)
                .unwrap()
                .endpoints
                .source
                .position,
            HandlePosition::Right
        );
        profile.scene.parallel_edge_spacing = 33.;
        e.set_scene_settings(profile.scene);
        assert_eq!(e.profile().scene.parallel_edge_spacing, 33.);
        check(&e, valid);
        e.set_branch_layout_mode(BranchLayoutMode::TopDown);
        frame(&mut e, &g);
        check(&e, valid);
        assert_eq!(
            e.view()
                .structural_route(child)
                .unwrap()
                .endpoints
                .source
                .position,
            HandlePosition::Bottom
        );
    }
}

#[test]
fn single_wing_bilateral_roots_reserve_both_horizontal_handles() {
    for wing in [BranchSide::Left, BranchSide::Right] {
        for nested in [false, true] {
            let mut g: Graph = Graph::new();
            let mut split = node(340., 240.).with_branch_layout(BranchLayoutMode::Bilateral);
            if nested {
                let parent =
                    g.add_node(node(340., 30.).with_branch_layout(BranchLayoutMode::TopDown));
                split = split.with_branch_parent(parent, 0);
            }
            let split = g.add_node(split);
            let x = if wing == BranchSide::Left { 80. } else { 620. };
            g.add_node(
                node(x, 240.)
                    .with_branch_parent(split, 0)
                    .with_branch_side(wing),
            );
            let mut profile = CanvasProfile::mindmap_derived();
            profile.connection.small_card_retreat_extent_px = 0.;
            profile.connection.node_connect_handle_visibility =
                NodeConnectHandleVisibility::HoveredOrSelected;
            let mut e = CanvasEngine::new(profile);
            e.select_node(&g, Some(split));
            let f = frame(&mut e, &g);
            let sides: Vec<_> = f.connect_handles().iter().map(|h| h.side).collect();
            if nested {
                assert!(sides.is_empty());
            } else {
                assert_eq!(sides, [HandlePosition::Top, HandlePosition::Bottom]);
            }
        }
    }
}

#[test]
fn focused_standalone_card_has_no_branch_depth() {
    let mut g: Graph = Graph::new();
    let free = g.add_node(node(80., 80.));
    let mut e = CanvasEngine::new(CanvasProfile::mindmap());
    e.set_focus_root(&g, Some(free));
    let f = frame(&mut e, &g);
    let card = f
        .foreground_nodes
        .iter()
        .find(|item| item.id == free)
        .unwrap();
    assert!(card.is_focus_root);
    assert_eq!(card.branch_depth, None);
}
