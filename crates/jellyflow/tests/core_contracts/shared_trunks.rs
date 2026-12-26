use jellyflow::*;
fn card(x: f32, y: f32) -> Node {
    Node::new("n", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(80., 40.))
}
#[test]
fn organic_thresholds_tangency_damping_and_explicit_waypoints() {
    let route = EdgeRoute::organic_trunk();
    assert_eq!(
        route,
        serde_json::from_str(r#"{"kind":"organic_trunk"}"#).unwrap()
    );
    assert_eq!(
        route,
        serde_json::from_str(&serde_json::to_string(&route).unwrap()).unwrap()
    );
    assert!(!route.supports_bend_handle() && route.center().is_none());
    for side in [
        HandlePosition::Top,
        HandlePosition::Left,
        HandlePosition::Bottom,
        HandlePosition::Right,
    ] {
        let u = match side {
            HandlePosition::Top => CanvasPoint::new(0., -1.),
            HandlePosition::Bottom => CanvasPoint::new(0., 1.),
            HandlePosition::Left => CanvasPoint::new(-1., 0.),
            HandlePosition::Right => CanvasPoint::new(1., 0.),
        };
        let v = CanvasPoint::new(-u.y, u.x);
        let dot = |p: CanvasPoint| p.x * u.x + p.y * u.y;
        for dx in [-40., 0., 24., 39.999, 40., 40.001, 200.] {
            let ends = EdgePosition {
                source: EdgeEndpointPosition {
                    point: CanvasPoint::default(),
                    position: side,
                },
                target: EdgeEndpointPosition {
                    point: u.scale(dx) + v.scale(4. * dx),
                    position: side.opposite(),
                },
            };
            for curvature in [0., 0.48, 1.] {
                for r in [
                    EdgeRoute::OrganicTrunk {
                        curvature,
                        stem_offset: 24.,
                        min_tangent_run: 14.,
                        underline: false,
                    },
                    EdgeRoute::MindmapBranch {
                        curvature,
                        underline: false,
                    },
                ] {
                    let path = resolve_edge_path(r, ends).unwrap();
                    let stem = dx >= 40. && matches!(r, EdgeRoute::OrganicTrunk { .. });
                    assert_eq!(path.commands.len(), if stem { 3 } else { 2 });
                    let j = if stem {
                        assert_eq!(path.commands[1], PathCommand::LineTo(u.scale(24.)));
                        24.
                    } else {
                        0.
                    };
                    let PathCommand::CubicTo {
                        control1, control2, ..
                    } = *path.commands.last().unwrap()
                    else {
                        panic!()
                    };
                    if dx >= 0. {
                        assert!(
                            dot(control1) >= j
                                && dot(control1) <= dot(control2) + 1e-5
                                && dot(control2) <= dx
                        );
                    }
                    if stem {
                        assert!(dot(control1) > j && dot(control1) - j <= 0.65 * (dx - j) + 1e-5);
                        assert_eq!(control1, u.scale(dot(control1)));
                    }
                }
            }
            let waypoint = CanvasPoint::new(8., 19.);
            let path = resolve_edge_path_ex(route, ends, &[waypoint], 0.).unwrap();
            assert_eq!(path.commands[1], PathCommand::LineTo(waypoint));
        }
    }
}
#[test]
fn group_width_is_independent_of_length_role_and_lod() {
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(10., 130.));
    let mut view = CanvasView::new();
    let mut edges = Vec::new();
    for (i, len) in [80., 240., 140., 180.].into_iter().enumerate() {
        let child = g.add_node(card(114. + len, i as f32 * 95.));
        edges.push(
            g.add_edge(
                Edge::with_anchors(
                    root,
                    EdgeAnchor::side(HandlePosition::Right),
                    child,
                    EdgeAnchor::side(HandlePosition::Left),
                    (),
                )
                .with_route(EdgeRoute::organic_trunk()),
            ),
        );
        view.sync_graph(&g);
        let plan = view.build_edge_paint_plan_for_edges(&g, &Default::default(), &edges);
        assert_eq!(plan.shared_trunks.len(), 1);
        let t = &plan.shared_trunks[0];
        assert_eq!(t.member_count, i as u32 + 1);
        assert_eq!(
            plan.trunk_commands(t).unwrap(),
            [
                PathCommand::MoveTo(CanvasPoint::new(90., 150.)),
                PathCommand::LineTo(CanvasPoint::new(114., 150.))
            ]
        );
    }
    let mut profile = CanvasProfile::default();
    profile.scene.edge_lod_policy = EdgeLodPolicy::adaptive();
    let mut engine = CanvasEngine::new(profile);
    let store = GraphStore::new(g);
    engine.sync(&store);
    let mut selection = Selection::default();
    selection.edges.insert(edges[0]);
    engine.set_selection(&store, selection);
    engine.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.2).unwrap());
    let mut m = MountPlan::default();
    let mut frame = FramePlan::default();
    engine.begin_frame_into(&store, ViewSize::new(800., 600.), &mut m);
    engine.finish_frame_into(&store, &mut m, &[], &mut frame);
    let plan = &frame.edge_plan;
    let t = &plan.shared_trunks[0];
    assert_eq!(plan.elevated_edges.len(), 1);
    assert!(plan.resting_edges[0].lod_opacity < plan.elevated_edges[0].lod_opacity);
    let palette = EdgeInkPalette::new(0, 1);
    let ink = |input| resolve_edge_ink(input, &palette, |c, _| c, |_| true).unwrap();
    let mut groups = TrunkStyleAccumulator::new();
    for zoom in [0.001, 0.2, 1., 4., 100000.] {
        groups.clear();
        for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
            groups.record_edge_item(
                item,
                EdgeStyle::new()
                    .with_color(7)
                    .with_opacity(0.5)
                    .with_taper(if item.selected { 8. } else { 10. }, 2.),
                1,
                2.,
            );
        }
        let mut stem = ink(groups.resolve(t, EdgeStyle::new(), zoom, 2.));
        groups.finish_stem(t, &mut stem);
        assert_eq!(stem.start_color, 7);
        let scaled = |w: f32| (w * zoom.sqrt()).clamp(1., MAX_STROKE_WIDTH_PX);
        let w = scaled(8.) + (scaled(2.) - scaled(8.)) * 0.2;
        assert!((stem.width_at(1.) - w).abs() < 1e-4);
        for role in [
            EdgeVisualRole::Hovered,
            EdgeVisualRole::Selected,
            EdgeVisualRole::KnifeCut,
            EdgeVisualRole::Emphasized,
            EdgeVisualRole::SpliceTarget,
            EdgeVisualRole::AttachTarget {
                label_slot: Some(0),
            },
        ] {
            for item in &plan.resting_edges {
                let mut leg = ink(EdgeInkInput::new(
                    item.kind,
                    EdgeStyle::new().with_taper(10., 2.),
                    zoom,
                    2.,
                )
                .with_role(role));
                groups.join_leg(item, &mut leg);
                assert!((leg.width_at(0.) - w).abs() < 1e-4);
                if zoom == 1. {
                    let base = w + (2. - w) * 0.075;
                    assert!(
                        (leg.width_at(0.075) - base * (1. + leg.role_multiplier) * 0.5).abs()
                            < 1e-4
                    );
                }
            }
        }
    }
}
#[test]
fn outline_rails_union_only_equal_indents_before_the_last_corner() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(10., 10.));
    for (i, x) in [35., 35., 51.].into_iter().enumerate() {
        graph.add_node(card(x, 90. + i as f32 * 90.).with_branch_parent(parent, i as i64));
    }
    let mut profile = CanvasProfile::mindmap_derived();
    profile.drop.orientation = BranchLayoutMode::IndentOutline;
    let mut engine = CanvasEngine::new(profile);
    let mut frame = FramePlan::default();
    let mut mount = MountPlan::default();
    engine.begin_frame_into(&graph, ViewSize::new(800., 600.), &mut mount);
    engine.finish_frame_into(&graph, &mut mount, &[], &mut frame);
    let plan = &frame.edge_plan;
    assert_eq!(plan.shared_trunks.len(), 2);
    for t in &plan.shared_trunks {
        assert_eq!(t.group.family, TrunkFamily::OutlineRail);
        let [PathCommand::MoveTo(a), PathCommand::LineTo(b)] = plan.trunk_commands(t).unwrap()
        else {
            panic!()
        };
        assert_eq!(a.y, 50.);
        assert_eq!(a.x, b.x);
        assert_eq!(b.y, if t.member_count == 2 { 190. } else { 280. });
    }
}

#[test]
fn svg_trunk_showcase() {
    let mut g: Graph = Graph::new();
    let mut colors = std::collections::HashMap::new();
    let mut trunk_colors = std::collections::HashMap::new();
    let shades = ["#0c9185", "#4575d0", "#9e60d3", "#e48138"];
    for (x, y, gap, route) in [
        (44., 185., 264., EdgeRoute::organic_trunk()),
        (650., 185., 58., EdgeRoute::organic_trunk()),
        (44., 551., 264., EdgeRoute::fork_spine()),
    ] {
        let root = g.add_node(card(x, y));
        trunk_colors.insert(root, if x > 600. { "#4575d0" } else { "#374669" });
        for (i, dy) in [-114., -38., 38., 114.].into_iter().enumerate() {
            let id = g.add_node(card(x + 80. + gap, y + dy));
            colors.insert(id, if x > 600. { "#4575d0" } else { shades[i] });
            let mut edge = Edge::with_anchors(
                root,
                EdgeAnchor::side(HandlePosition::Right),
                id,
                EdgeAnchor::side(HandlePosition::Left),
                (),
            )
            .with_route(route)
            .with_target_marker(EdgeMarkerKind::None);
            if x < 600. && y < 300. {
                edge = edge.with_source_marker(EdgeMarkerKind::Circle);
            }
            g.add_edge(edge);
        }
    }
    let root = g.add_node(card(650., 420.).with_branch_layout(BranchLayoutMode::IndentOutline));
    for i in 0..4 {
        let id = g.add_node(card(690., 488. + i as f32 * 65.).with_branch_parent(root, i));
        colors.insert(id, "#0c9185");
    }
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::organic_trunk()));
    view.sync_graph(&g);
    let options = SvgExportOptions::new()
        .with_scope(SvgExportScope::rect(CanvasRect::new(
            CanvasPoint::default(),
            CanvasSize::new(1010., 770.),
        )))
        .with_padding(0.)
        .with_background(Some("#f4f7fc".into()));
    let edge_style = |e: &EdgePaintItem| {
        let s = SvgEdgeStyle::new().with_stroke_color(colors[&e.target]);
        if e.trunk_group
            .is_some_and(|k| k.family == TrunkFamily::OrganicTrunk)
        {
            s.with_taper(9., 2.)
        } else {
            s.with_stroke_width(4.)
        }
    };
    let trunk_style = |target: &EdgeStyleTarget| {
        let EdgeStyleTarget::SharedTrunk { item, .. } = target else {
            panic!()
        };
        assert_eq!(item.member_count, 4);
        SvgEdgeStyle::new().with_stroke_color(
            trunk_colors
                .get(&item.group.parent)
                .copied()
                .unwrap_or("#0c9185"),
        )
    };
    let backdrop = |_: CanvasRect| {
        [(44,43,"Organic trunk   /   tapered rainbow"),(650,43,"Organic trunk   /   steep split"),(44,408,"Fork spine"),(650,408,"Indent outline")]
            .into_iter().map(|(x,y,title)|format!(r##"<text x="{x}" y="{y}" font-family="Arial" font-size="20" font-weight="bold" fill="#182b4a">{title}</text>"##)).collect()
    };
    let svg = export_svg_with(
        &g,
        &view,
        &options,
        &SvgExportCallbacks::new()
            .with_edge_style(&edge_style)
            .with_trunk_style(&trunk_style)
            .with_node_override(&|id, r, _| {
                let color = colors.get(&id).copied().unwrap_or("#374669");
                Some(SvgNodeOverride::replace(format!(
                    r#"<rect x="{}" y="{}" width="80" height="40" rx="10" fill="{color}"/>"#,
                    r.left(),
                    r.top()
                )))
            })
            .with_backdrop_svg(&backdrop),
    );
    assert_eq!(svg.matches("data-marker-start").count(), 1);
    assert_eq!(svg.matches("data-trunk=").count(), 6);
    assert_eq!(svg.matches("data-structural=").count(), 4);
    let translucent = export_svg_with(
        &g,
        &view,
        &options,
        &SvgExportCallbacks::new().with_edge_style(&|_| {
            SvgEdgeStyle::new()
                .with_stroke_color("#4575d0")
                .with_taper(8., 2.)
                .with_opacity(0.6)
        }),
    );
    assert_eq!(translucent.matches(r#"<g opacity="0.6">"#).count(), 4);
    assert!(translucent.contains(r#"-ink" opacity="0.6""#));
    assert_eq!(translucent.matches("data-edge=").count(), 12);
    if let Some(path) = std::env::var_os("JELLYFLOW_TRUNK_SVG") {
        std::fs::write(path, svg).unwrap();
    }
}

#[test]
fn pre_fan_eligibility_is_canonical_and_zero_stems_share_the_available_slots() {
    for derived in [true, false] {
        let mut graph: Graph = Graph::new();
        let root = graph.add_node(card(10., 120.));
        let mut view = CanvasView::new();
        let mut edges = Vec::new();
        if derived {
            view.set_structural_connectors(StructuralConnectorMode::derived(
                EdgeRoute::organic_trunk(),
            ));
        }
        let mut children = Vec::new();
        for (i, (x, stem_offset)) in [
            (129., 24.),
            (130., 24.),
            (if derived { 129. } else { 400. }, 0.),
        ]
        .into_iter()
        .enumerate()
        {
            let route = EdgeRoute::OrganicTrunk {
                stem_offset,
                curvature: 0.48,
                min_tangent_run: 14.,
                underline: false,
            };
            let child = graph.add_node(
                card(x, i as f32 * 120.)
                    .with_branch_side(BranchSide::Right)
                    .with_branch_parent(root, i as i64),
            );
            children.push(child);
            if !derived {
                edges.push(
                    graph.add_edge(
                        Edge::with_anchors(
                            root,
                            EdgeAnchor::side(HandlePosition::Right),
                            child,
                            EdgeAnchor::side(HandlePosition::Left),
                            (),
                        )
                        .with_route(route),
                    ),
                );
            }
        }
        view.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
        view.sync_graph(&graph);
        view.refresh_routes(&graph);
        let mut ys = Vec::new();
        for (i, &child) in children.iter().enumerate() {
            let (source, trunk) = if derived {
                let r = view.structural_route(child).unwrap();
                (r.endpoints.source, r.trunk_segment)
            } else {
                let r = view.edge_route(edges[i]).unwrap();
                (r.endpoints.source, r.trunk_segment)
            };
            assert_eq!(trunk.is_some(), i == 1);
            ys.push(source.point.y);
        }
        assert!(
            ys[0] < 140. && ys[1] == 140. && ys[2] > 140.,
            "derived={derived} {ys:?}"
        );
        if derived {
            // Derived routes inherit from the parent, so switch the whole family at once.
            view.set_structural_connectors(StructuralConnectorMode::derived(
                EdgeRoute::OrganicTrunk {
                    stem_offset: 0.,
                    curvature: 0.48,
                    min_tangent_run: 14.,
                    underline: false,
                },
            ));
            view.refresh_routes(&graph);
            for child in children {
                assert!(
                    view.structural_route(child)
                        .unwrap()
                        .trunk_segment
                        .is_none()
                );
            }
        }
    }
}
#[test]
fn coincident_ports_and_subpixel_stem_offsets_keep_separate_ownership() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(10., 120.));
    let ports =
        ["one", "two"].map(|name| graph.add_port(Port::new(root, name, PortDirection::Out)));
    let mut edges = Vec::new();
    for (i, offset) in [24., 24., 24.0001].into_iter().enumerate() {
        let child = graph.add_node(card(320., i as f32 * 100.));
        edges.push(
            graph.add_edge(
                Edge::with_anchors(
                    root,
                    EdgeAnchor::Port(ports[i % 2]),
                    child,
                    EdgeAnchor::side(HandlePosition::Left),
                    (),
                )
                .with_route(EdgeRoute::OrganicTrunk {
                    stem_offset: offset,
                    curvature: 0.48,
                    min_tangent_run: 14.,
                    underline: false,
                })
                .with_source_marker(EdgeMarkerKind::Bar),
            ),
        );
    }
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    let measured = ports.map(|id| MeasuredPort {
        id,
        side: HandlePosition::Right,
        rect_in_node: CanvasRect::new(CanvasPoint::new(60., 15.), CanvasSize::new(10., 10.)),
    });
    view.set_node_geometry(
        &graph,
        root,
        view.node_rect(&graph, root).unwrap(),
        Some(&measured),
        MeasurementKind::Canonical,
    );
    let plan = view.build_edge_paint_plan_for_edges(&graph, &Default::default(), &edges);
    assert_eq!(plan.shared_trunks.len(), 3);
    for t in &plan.shared_trunks {
        assert_eq!(t.source_marker, EdgeMarkerKind::Bar);
        assert!(t.source_marker_backoff_px > 0.);
        assert_eq!(t.member_count, 1);
    }
    assert!(
        plan.resting_edges
            .iter()
            .all(|e| e.source_marker == EdgeMarkerKind::None && e.source_marker_backoff_px == 0.)
    );
}

#[test]
fn threshold_leg_reconnect_is_clamped_at_midpoint() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(10., 120.));
    let b = g.add_node(card(130., 120.));
    let id = g.add_edge(
        Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Right),
            b,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(EdgeRoute::organic_trunk()),
    );
    let mut engine = CanvasEngine::default();
    engine.sync(&g);
    let mut s = Selection::default();
    s.edges.insert(id);
    engine.set_selection(&g, s);
    let mount = engine.begin_frame(&g, ViewSize::new(800., 600.));
    let frame = engine.finish_frame(&g, mount, []);
    let knob = frame
        .reconnect_knobs()
        .iter()
        .find(|k| k.endpoint == EdgeEndpoint::Source)
        .unwrap();
    assert_eq!(knob.screen_pos, ViewPoint::new(122., 140.));
}
#[test]
fn selected_svg_uses_only_its_own_rail_extent_and_marker() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(card(20., 100.));
    let [selected, _] = [180., 380.].map(|y| {
        let child = graph.add_node(card(360., y));
        graph.add_edge(
            Edge::with_anchors(
                root,
                EdgeAnchor::side(HandlePosition::Right),
                child,
                EdgeAnchor::side(HandlePosition::Left),
                (),
            )
            .with_route(EdgeRoute::fork_spine())
            .with_source_marker(if y > 300. {
                EdgeMarkerKind::Circle
            } else {
                EdgeMarkerKind::None
            }),
        )
    });
    let mut view = CanvasView::new();
    view.sync_graph(&graph);
    view.selection_mut().edges.insert(selected);
    let svg = export_svg_with(
        &graph,
        &view,
        &SvgExportOptions::new().with_scope(SvgExportScope::Selection),
        &SvgExportCallbacks::new().with_trunk_style(&|target| {
            assert!(matches!(
                target,
                EdgeStyleTarget::SharedTrunk {
                    item: SharedTrunkPaintItem {
                        member_count: 1,
                        ..
                    },
                    ..
                }
            ));
            SvgEdgeStyle::new()
                .with_stroke_color("#ae56cf")
                .with_opacity(0.6)
                .with_stroke_width(5.)
                .with_cap(StrokeCap::Butt)
                .with_dash_array("5 3")
        }),
    );
    assert!(!svg.contains("data-marker-start"));
    let arms: Vec<_> = svg.lines().filter(|l| l.contains("data-trunk=")).collect();
    assert_eq!(arms.len(), 2);
    assert!(
        arms.iter()
            .all(|l| l.contains("#ae56cf") && l.contains("5 3") && l.contains("butt"))
    );
    assert!(arms.iter().any(|l| l.contains("190")));
    assert!(!arms.iter().any(|l| l.contains("390")));
}

#[test]
fn target_fan_out_cannot_reclassify_a_canonical_stem() {
    let mut graph: Graph = Graph::new();
    let dest = graph.add_node(card(90., 250.));
    let edges = [9., 11.].map(|x| {
        let source = graph.add_node(card(x, 100.));
        graph.add_edge(
            Edge::with_anchors(
                source,
                EdgeAnchor::side(HandlePosition::Right),
                dest,
                EdgeAnchor::side(HandlePosition::Top),
                (),
            )
            .with_route(EdgeRoute::organic_trunk()),
        )
    });
    let mut view = CanvasView::new();
    view.set_side_anchor_fan_out(SideAnchorFanOutPolicy::balanced());
    view.sync_graph(&graph);
    view.refresh_routes(&graph);
    for (i, id) in edges.into_iter().enumerate() {
        let r = view.edge_route(id).unwrap();
        assert_ne!(r.endpoints.target.point.x, 130.);
        assert_eq!(r.trunk_segment.is_some(), i == 0);
    }
}

#[path = "shared_trunks/audit.rs"]
mod audit;
