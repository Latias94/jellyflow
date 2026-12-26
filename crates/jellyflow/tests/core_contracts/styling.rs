use jellyflow::*;
use serde_json::json;

#[test]
fn semantic_tokens_and_ink_are_backend_independent() {
    let c = Rgba8::rgba(12, 34, 56, 78);
    assert_eq!(
        serde_json::to_value(c).unwrap(),
        json!({"r":12,"g":34,"b":56,"a":78})
    );
    assert_eq!(Rgba8::from(<[u8; 4]>::from(c)), c);
    assert_eq!(c.lighten(1.).a, 78);
    assert_eq!(c.darken(1.).to_hex(), 0);
    assert_eq!(c.with_alpha_f32(0.5).a, 128);
    for p in [CanvasPalette::light(), CanvasPalette::dark()] {
        assert_ne!(p.drop.merge_stroke, p.edges.invalid);
        assert_ne!(p.interaction.lasso_stroke, p.interaction.marquee_stroke);
        assert_eq!(
            p.drop.external_fill.is_dark(),
            p.surface.background.is_dark()
        );
        assert_eq!(p.map_color(<[u8; 4]>::from).map_color(Rgba8::from), p);
        let mut input =
            EdgeInkInput::new(EdgeKind::Flow, EdgeStyle::new().with_gradient(c, c), 1., 4.);
        input.role = EdgeVisualRole::Selected;
        let ink = |mode| {
            resolve_edge_ink(input.with_emphasis_mode(mode), &p.edges, |c, _| c, |_| true).unwrap()
        };
        assert!(!ink(EdgeEmphasisMode::Default).has_gradient);
        assert_eq!(ink(EdgeEmphasisMode::Default).width_px, 5.8);
        assert_eq!(ink(EdgeEmphasisMode::None).width_px, 4.);
        assert_eq!(
            ink(EdgeEmphasisMode::Custom(EdgeEmphasisScale {
                selected: 2.,
                ..Default::default()
            }))
            .width_px,
            8.
        );
    }
    let mut hits = FrameHits::default();
    let node = NodeId::from_u64(1);
    hits.set_node_chrome_hint(
        node,
        NodeChromeHint {
            corner_radius: Some(12.),
        },
    );
    assert_eq!(
        concentric_radius(
            hits.node_chrome_hint(node).unwrap().corner_radius.unwrap(),
            3.
        ),
        15.
    );
    hits.clear();
    assert_eq!(hits.node_chrome_hint(node), None);
}

#[test]
fn serde_compat_flat_minimap_and_summary() {
    let old = json!({"minimap_size":{"width":185,"height":120},"minimap_min_viewport":{"width":520,"height":400},"minimap_margin_px":13});
    let mut scene: SceneSettings = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(scene.minimap.insets, ViewInsets::all(13.));
    assert_eq!(scene.minimap.size, ViewSize::new(185., 120.));
    assert_eq!(scene.minimap.min_viewport, ViewSize::new(520., 400.));
    assert_eq!(scene.summary_bracket_shape, SummaryBracketShape::CurlyBrace);
    let mut mixed = old.clone();
    mixed["minimap_insets"] = json!(ViewInsets::all(5.));
    mixed["minimap"] = json!({"inner_padding_px": 3., "size": {"width": 123., "height": 98.}});
    let partial = serde_json::from_value::<SceneSettings>(mixed.clone())
        .unwrap()
        .minimap;
    assert_eq!(partial.size, ViewSize::new(123., 98.));
    assert_eq!(partial.min_viewport, scene.minimap.min_viewport);
    assert_eq!(partial.insets, ViewInsets::all(5.));
    assert_eq!(partial.inner_padding_px, 3.);
    mixed["minimap"]["insets"] = json!(ViewInsets::all(2.));
    assert_eq!(
        serde_json::from_value::<SceneSettings>(mixed)
            .unwrap()
            .minimap
            .insets,
        ViewInsets::all(2.)
    );
    let mut legacy = old;
    legacy["minimap_insets"] = json!(ViewInsets::all(3.));
    assert_eq!(
        serde_json::from_value::<SceneSettings>(legacy)
            .unwrap()
            .minimap
            .insets,
        ViewInsets::all(3.)
    );
    scene.minimap.placement = MiniMapPlacement::TopLeft;
    scene.minimap.inner_padding_px = 2.;
    let mut wire = serde_json::to_value(scene).unwrap();
    assert!(wire.get("minimap_size").is_none());
    wire["minimap_margin_px"] = json!(222.);
    assert_eq!(
        serde_json::from_value::<SceneSettings>(wire).unwrap(),
        scene
    );
    let old = json!({"parent":NodeId::from_u64(1),"targets":[NodeId::from_u64(2)]});
    assert_eq!(
        serde_json::from_value::<BranchSummary>(old).unwrap().shape,
        None
    );
}

fn card(x: f32, y: f32) -> Node {
    Node::new("Card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(90., 50.))
}
fn save(name: &str, svg: &str) {
    if let Some(dir) = std::env::var_os("JELLYFLOW_STYLE_SVG") {
        std::fs::write(
            std::path::PathBuf::from(dir).join(format!("{name}.svg")),
            svg,
        )
        .unwrap();
    }
}

#[test]
fn summary_shape_changes_rebuild_cached_geometry_and_resolve_one_style_per_item() {
    use SummaryBracketShape::*;
    let mut g: Graph = Graph::new();
    let root = g.add_node(card(0., 120.));
    let a = g.add_node(card(250., 20.).with_branch_parent(root, 0));
    let b = g.add_node(card(250., 220.).with_branch_parent(root, 1));
    g.add_node(card(510., 120.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let store = GraphStore::new(g);
    let mut engine = CanvasEngine::default();
    engine.sync(&store);
    let mut scene = engine.profile().scene;
    scene.structural_connectors = StructuralConnectorMode::derived(EdgeRoute::organic_trunk());
    for shape in [CurlyBrace, SquareBracket, StraightBar, CurlyBrace] {
        scene.summary_bracket_shape = shape;
        engine.set_scene_settings(scene);
        let mount = engine.begin_frame(&store, ViewSize::new(800., 500.));
        let frame = engine.finish_frame(&store, mount, []);
        let bracket = &frame.edge_plan.summary_brackets[0];
        assert_eq!(bracket.shape, shape);
        assert_eq!(
            EdgeStyleTarget::from_summary_bracket(bracket).role(),
            EdgeInkInput::from_summary_bracket(bracket, EdgeInkStyle::<Rgba8>::new(), 1., 2.).role
        );
        let path = frame.edge_plan.bracket_path(bracket).unwrap();
        assert_eq!(
            path.commands
                .iter()
                .any(|c| matches!(c, PathCommand::CubicTo { .. })),
            shape == CurlyBrace
        );
        if shape != CurlyBrace {
            assert_eq!(
                path.commands.len(),
                if shape == SquareBracket { 6 } else { 4 }
            );
        }
        let calls = std::cell::Cell::new(0);
        let style = |t: EdgeStyleTarget<'_>| {
            calls.set(calls.get() + 1);
            match t {
                EdgeStyleTarget::SummaryBracket { item } => {
                    assert_eq!(item.shape, shape);
                    SvgEdgeStyle::new()
                        .with_stroke_css("#8646ac")
                        .with_stroke_width(3.)
                        .with_class("summary")
                }
                EdgeStyleTarget::SharedTrunk { item, .. } => {
                    assert_eq!(item.member_count, 2);
                    SvgEdgeStyle::new()
                        .with_taper(12., 3.)
                        .with_fill_css("#157e89")
                }
                EdgeStyleTarget::Edge { .. } => SvgEdgeStyle::new()
                    .with_taper(12., 3.)
                    .with_gradient("#157e89", "#4360a8"),
                _ => panic!(),
            }
        };
        let svg = export_svg_with(
            &store,
            engine.view(),
            &SvgExportOptions::default().with_background(Some("white".into())),
            &SvgExportCallbacks::new().with_style_resolver(&style),
        );
        assert_eq!(calls.get(), 4);
        assert!(svg.contains("#8646ac"));
        assert!(svg.contains(r#"class="summary""#));
        assert!(
            svg.lines()
                .any(|l| l.contains("data-trunk") && l.contains("Z") && l.contains("#157e89"))
        );
        save(&format!("{shape:?}"), &svg);
        if shape == SquareBracket {
            let svg = export_svg_with(
                &store,
                engine.view(),
                &SvgExportOptions::default(),
                &SvgExportCallbacks::new().with_style_resolver(&|t| {
                    let style = match t {
                        EdgeStyleTarget::SharedTrunk { .. } => {
                            EdgeInkStyle::new().with_target_marker(EdgeMarkerKind::Diamond)
                        }
                        EdgeStyleTarget::SummaryBracket { .. } => EdgeInkStyle::new()
                            .with_markers(EdgeMarkerKind::CircleOpen, EdgeMarkerKind::Bar),
                        _ => EdgeInkStyle::new()
                            .with_source_marker(EdgeMarkerKind::Circle)
                            .with_marker_color(Rgba8::from_hex(0x102030))
                            .with_source_marker_color(Rgba8::from_hex(0x405060)),
                    };
                    SvgEdgeStyle::from(style)
                }),
            );
            assert!(
                svg.contains(r#"data-marker-start="circle" stroke="none" fill="rgba(64,80,96,1)""#),
                "{svg}"
            );
            assert!(
                svg.contains(r#"data-marker-end="diamond" stroke="none" fill="rgba(16,32,48,1)""#)
            );
            assert!(svg.contains(r#"data-marker-start="circle-open""#));
            assert!(svg.contains(r#"data-marker-end="bar""#));
        }
    }
}

#[test]
fn export_crossings_keep_dash_phase_and_vector_ink() {
    use HandlePosition::*;
    let mut g: Graph = Graph::new();
    let nodes =
        [(0., 150.), (510., 150.), (255., 0.), (255., 300.)].map(|(x, y)| g.add_node(card(x, y)));
    let mut wire = |a: usize, b: usize, from, to, z: i32| {
        g.add_edge(
            Edge::with_anchors(
                nodes[a],
                EdgeAnchor::side(from),
                nodes[b],
                EdgeAnchor::side(to),
                (),
            )
            .with_route(EdgeRoute::Straight)
            .with_z_index(z),
        )
    };
    let horizontal = wire(0, 1, Right, Left, 0);
    wire(2, 3, Bottom, Top, 1);
    let store = GraphStore::new(g);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    for (name, policy) in [
        ("off", EdgeCrossingPolicy::None),
        (
            "gap",
            EdgeCrossingPolicy::Gap {
                width_px: 24.,
                max_crossings: 8,
            },
        ),
        (
            "bridge",
            EdgeCrossingPolicy::Bridge {
                width_px: 24.,
                max_crossings: 8,
            },
        ),
        (
            "halo",
            EdgeCrossingPolicy::Halo {
                width_px: 24.,
                max_crossings: 8,
            },
        ),
    ] {
        let opts = SvgExportOptions::default()
            .with_edge_crossings(policy)
            .with_canvas_background(CanvasBackground::cross(24., 2., 1.))
            .with_background(Some("white".into()));
        let native = export_svg(&store, &view, &opts);
        assert!(native.contains("<pattern"));
        assert_eq!(native.contains("<mask "), name == "halo");
        assert!(!native.contains("radialGradient"));
        save(&format!("{name}-native"), &native);
        let thick = export_svg_with(
            &store,
            &view,
            &opts,
            &SvgExportCallbacks::new().with_style_resolver(&|_| {
                SvgEdgeStyle::from(
                    EdgeInkStyle::new()
                        .with_width(20.)
                        .with_markers(EdgeMarkerKind::None, EdgeMarkerKind::None),
                )
            }),
        );
        save(&format!("{name}-thick"), &thick);
        let key = format!("data-edge=\"{horizontal}\"");
        let runs = polygons(&thick, &key);
        match name {
            "gap" => {
                assert_eq!(runs.len(), 2);
                assert_eq!(
                    runs[0].iter().step_by(2).copied().fold(f32::MIN, f32::max),
                    288.
                );
                assert_eq!(
                    runs[1].iter().step_by(2).copied().fold(f32::MAX, f32::min),
                    312.
                );
                assert_eq!(&runs[0][2..6], &[288., 185., 288., 165.]);
            }
            "halo" => {
                assert_eq!(runs.len(), 4);
                let gradients: Vec<_> = elements(&thick, "linearGradient").map(axis).collect();
                assert_eq!(
                    gradients,
                    [[288., 175., 293.4, 175.], [306.6, 175., 312., 175.]]
                );
                for (run, (a, b)) in
                    runs.iter()
                        .zip([(90., 288.), (288., 293.4), (306.6, 312.), (312., 510.)])
                {
                    assert_eq!(&run[..4], &[a, 185., b, 185.]);
                }
                assert_eq!(&runs[1][4..8], &[293.4, 165., 288., 165.]);
                let stops: Vec<_> = elements(&thick, "stop")
                    .map(|s| (attr(s, "offset"), attr(s, "stop-opacity")))
                    .collect();
                assert_eq!(stops, [("0", "1"), ("1", "0"), ("0", "0"), ("1", "1")]);
            }
            "bridge" => {
                assert_eq!(runs.len(), 1);
                assert_eq!(
                    &runs[0][..10],
                    &[
                        90., 175., 288., 175., 288., 159.16, 312., 159.16, 312., 175.
                    ]
                );
                let bands = export_svg_with(
                    &store,
                    &view,
                    &opts,
                    &SvgExportCallbacks::new().with_style_resolver(&|_| {
                        plain_taper()
                            .with_gradient("red", "blue")
                            .with_cap(StrokeCap::Round)
                    }),
                );
                let axes: Vec<_> = elements(&bands, "linearGradient")
                    .filter(|e| e.contains(&horizontal.to_string()))
                    .map(axis)
                    .collect();
                let paths = polygons(&bands, &key);
                assert_eq!(axes.len(), paths.len());
                assert!(axes.len() > 5);
                let [x, y, u, v] = axes[0];
                near(x, 90.);
                near(y, 175.);
                near(v, 175.);
                let total = u - x;
                assert!(total > 420.);
                let mut progress = 0.;
                for (p, [x, y, u, v]) in paths.iter().zip(axes) {
                    let len = (u - x).hypot(v - y);
                    if len > total * 2. {
                        continue;
                    } // constant-progress fan
                    near(len, total);
                    let q = ((p[0] - x) * (u - x) + (p[1] - y) * (v - y)) / (len * len);
                    assert!(q + 0.01 >= progress);
                    progress = q;
                }
                assert!(progress > 0.48);
                save("bridge-bands", &bands);
            }
            _ => assert_eq!(runs, [vec![90., 175., 510., 175.]]),
        }

        assert_eq!(
            native
                .lines()
                .any(|l| l.contains("data-edge=") && l.contains('C')),
            name == "bridge"
        );
        let svg = export_svg_with(
            &store,
            &view,
            &opts,
            &SvgExportCallbacks::new().with_style_resolver(&|_| {
                SvgEdgeStyle::new()
                    .with_taper(14., 3.)
                    .with_gradient("#1364aa", "#169970")
                    .with_dash_pattern([40., 5.])
                    .with_dash_offset(3.)
                    .with_class("wire&ink")
            }),
        );
        assert!(svg.contains("wire&amp;ink"));
        assert!(svg.matches('Z').count() > 8);
        assert!(svg.contains("linearGradient"));
        assert!(!svg.contains("NaN"));
        save(name, &svg);
    }
}

#[test]
fn hull_callback_and_tapered_label_cuts_keep_markers_and_css() {
    let mut g: Graph = Graph::new();
    let group = g.add_node(
        card(0., 0.)
            .with_fixed_size(CanvasSize::new(590., 180.))
            .with_is_container(true),
    );
    let a = g.add_node(card(40., 70.).with_container(group));
    let b = g.add_node(card(450., 70.).with_container(group));
    g.add_edge(
        Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Right),
            b,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(EdgeRoute::Straight)
        .with_label("Flow"),
    );
    let store = GraphStore::new(g);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.set_container_hull(group, Some(HullOptions::new(32., 14.)));
    let options = SvgExportOptions::default()
        .with_hull_style(ContainerHullStyle {
            stroke: Some(Rgba8::from_hex(0x822311)),
            ..Default::default()
        })
        .with_canvas_background(CanvasBackground::lines(32., 1.));
    let hull = |id| {
        assert_eq!(id, group);
        ContainerHullOverride::Style(ContainerHullStyle {
            fill: Some(Rgba8::rgba(232, 241, 254, 170)),
            stroke: Some(Rgba8::from_hex(0x4a6592)),
            stroke_width: 2.,
            dash: Some([7., 4.]),
        })
    };
    let style = |_: EdgeStyleTarget<'_>| {
        SvgEdgeStyle::from(
            EdgeInkStyle::new()
                .with_taper(12., 3.)
                .with_color(Rgba8::from_hex(0x2160af))
                .with_halo(EdgeHalo::new(Rgba8::rgba(51, 110, 198, 64)))
                .with_markers(EdgeMarkerKind::Circle, EdgeMarkerKind::Arrow)
                .with_endpoint_backoff(5., 5.)
                .with_label_knockout(4.),
        )
        .with_class("connector")
    };
    let svg = export_svg_with(
        &store,
        &view,
        &options,
        &SvgExportCallbacks::new()
            .with_style_resolver(&style)
            .with_hull_style(&hull),
    );
    assert!(svg.find("data-hull=").unwrap() < svg.find("data-edge=").unwrap());
    assert!(svg.contains(r#"stroke-dasharray="7 4""#));
    assert!(svg.contains("data-marker-start") && svg.contains("data-marker-end"));
    assert!(svg.contains("data-halo") && svg.contains("data-edge-label"));
    let path = svg.lines().find(|l| l.contains("data-edge=")).unwrap();
    assert_eq!(path.matches('Z').count(), 2);
    save("hull", &svg);
    for (local, visible) in [
        (ContainerHullOverride::Inherit, true),
        (ContainerHullOverride::Hide, false),
    ] {
        let svg = export_svg_with(
            &store,
            &view,
            &options,
            &SvgExportCallbacks::new()
                .with_hull_style(&|_| local)
                .with_style_resolver(&|_| {
                    SvgEdgeStyle::from(EdgeInkStyle::new().without_label_knockout())
                }),
        );
        assert_eq!(svg.contains("data-hull="), visible);
        assert!(svg.contains("data-edge-label"));
        assert!(!svg.contains("-labels\" maskUnits="));
    }
}

#[test]
fn active_labels_hit_sizes_knockouts_and_concentric_radii() {
    assert_eq!(MinHitSizes::default(), MinHitSizes::ZERO);
    assert_eq!(
        MinHitSizes::COMFORTABLE,
        MinHitSizes::uniform(ViewSize::new(24., 24.))
    );
    for flags in 0..16 {
        assert_eq!(
            should_dim_edge_label(
                flags & 1 != 0,
                flags & 2 != 0,
                flags & 4 != 0,
                flags & 8 != 0
            ),
            flags == 8
        );
    }
    for (width, r, outset, want) in [
        (100., 0., 0., 0.),
        (100., 4., 2., 6.),
        (100., 10., 3., 10.),
        (20., 999., 0., 10.),
        (100., -4., 2., 2.),
        (100., f32::NAN, 2., 0.),
        (100., 4., f32::INFINITY, 0.),
    ] {
        let rect = ViewRect::new(ViewPoint::default(), ViewSize::new(width, 20.));
        assert_eq!(concentric_radius_for_rect(r, outset, rect), want);
    }
    let base = EdgeInkStyle::new()
        .with_gradient(Rgba8::from_hex(1), Rgba8::from_hex(2))
        .with_taper(6., 3.)
        .with_opacity(0.)
        .with_dash(3., 4.)
        .with_animated(true)
        .with_halo(EdgeHalo::new(Rgba8::from_hex(3)))
        .with_source_marker(EdgeMarkerKind::Circle);
    assert_eq!(base.label_knockout.padding(), Some(1.));
    let custom = EdgeInkStyle::new()
        .without_halo()
        .with_solid()
        .without_label_knockout()
        .with_source_marker(EdgeMarkerKind::None)
        .with_animated(false)
        .reset(EdgeStyleField::TargetColor);
    let merged = EdgeStyle::merge_over_retained(&base, &custom);
    assert_eq!(merged.target_color, None);
    assert_eq!(merged.color, base.color);
    assert_eq!(
        (merged.width, merged.end_width, merged.opacity),
        (Some(6.), Some(3.), Some(0.))
    );
    assert_eq!(merged.animated, Some(false));
    assert_eq!(merged.source_marker, Some(EdgeMarkerKind::None));
    assert_eq!(merged.dash, Some(None));
    assert_eq!(merged.halo, Some(None));
    assert_eq!(merged.label_knockout.padding(), None);
}

// Parse the deliberately small path grammar emitted by the vector stroke writer.
fn elements<'a>(svg: &'a str, tag: &str) -> impl Iterator<Item = &'a str> {
    svg.split('<')
        .filter_map(|s| s.split_once('>').map(|v| v.0))
        .filter(move |s| s.split_whitespace().next() == Some(tag))
}
fn attr<'a>(e: &'a str, key: &str) -> &'a str {
    e.split_once(&format!(" {key}=\""))
        .unwrap_or_else(|| panic!("missing {key} in {e}"))
        .1
        .split_once('"')
        .unwrap()
        .0
}
fn numbers(data: &str) -> Vec<f32> {
    data.split(|c: char| c.is_whitespace() || "MLCZ".contains(c))
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap())
        .collect()
}
fn polygons(svg: &str, key: &str) -> Vec<Vec<f32>> {
    elements(svg, "path")
        .filter(|e| e.contains(key))
        .flat_map(|e| attr(e, "d").split_terminator('Z').map(numbers))
        .collect()
}
fn axis(e: &str) -> [f32; 4] {
    ["x1", "y1", "x2", "y2"].map(|k| attr(e, k).parse().unwrap())
}
fn near(x: f32, y: f32) {
    assert!((x - y).abs() < 0.001, "{x} vs {y}");
}
fn straight(length: f32) -> (GraphStore, CanvasView) {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(-90., 0.));
    let b = g.add_node(card(length, 0.));
    g.add_edge(
        Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Right),
            b,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(EdgeRoute::Straight),
    );
    let store = GraphStore::new(g);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    (store, view)
}
fn plain_taper() -> SvgEdgeStyle {
    SvgEdgeStyle::from(
        EdgeInkStyle::new()
            .with_taper(4., 2.)
            .with_cap(StrokeCap::Butt)
            .with_markers(EdgeMarkerKind::None, EdgeMarkerKind::None),
    )
}
#[test]
fn long_tapered_dashes_jump_to_crop_and_reach_document_end() {
    let (store, view) = straight(30000.);
    let render = |scope| {
        export_svg_with(
            &store,
            &view,
            &SvgExportOptions::default().with_scope(scope),
            &SvgExportCallbacks::new()
                .with_style_resolver(&|_| plain_taper().with_dash_pattern([1., 1.])),
        )
    };
    let clip = CanvasRect::new(CanvasPoint::new(19998., 20.), CanvasSize::new(12., 10.));
    let crop = render(SvgExportScope::rect(clip));
    let runs = polygons(&crop, "data-edge=");
    assert!(runs.len() < 12 && runs.iter().any(|r| r[0] == 20000. && r[2] == 20001.));
    let full = render(SvgExportScope::AllVisible);
    let runs = polygons(&full, "data-edge=");
    assert_eq!(runs.len(), 15000);
    for (index, run) in runs.iter().enumerate() {
        let start = 2. * index as f32;
        assert_eq!(
            [run[0], run[2], run[4], run[6]],
            [start, start + 1., start + 1., start]
        );
    }
}
#[test]
fn tapered_round_dots_and_invalid_dash_fallback() {
    let (store, view) = straight(100.);
    let render = |style: SvgEdgeStyle| {
        export_svg_with(
            &store,
            &view,
            &SvgExportOptions::default(),
            &SvgExportCallbacks::new().with_style_resolver(&|_| style.clone()),
        )
    };
    let svg = render(
        plain_taper()
            .with_cap(StrokeCap::Round)
            .with_dash_pattern([0., 6.]),
    );
    let dots: Vec<_> = elements(&svg, "circle")
        .filter(|e| e.contains("data-edge="))
        .collect();
    assert_eq!(dots.len(), 17);
    for (i, dot) in dots.iter().enumerate() {
        let d = i as f32 * 6.;
        near(attr(dot, "cx").parse().unwrap(), d);
        near(attr(dot, "cy").parse().unwrap(), 25.);
        near(attr(dot, "r").parse().unwrap(), 2. - d / 100.);
    }
    assert!(polygons(&svg, "data-edge=").is_empty());
    save("dots", &svg);
    for array in ["2 NaN", "inf 4", "2em 6", "0 0", "none"] {
        let svg = render(plain_taper().with_dash_array(array));
        let runs = polygons(&svg, "data-edge=");
        assert_eq!(runs.len(), 1);
        assert_eq!((runs[0][0], runs[0][2]), (0., 100.));
    }
}
#[test]
fn exclusive_grid_marks_and_open_markers() {
    let (store, view) = straight(100.);
    for major_radius in [0., 3.] {
        let bg = CanvasBackground::new(BackgroundPattern::Dots {
            spacing: 32.,
            radius: 1.,
            major_every: 3,
            major_radius,
        });
        let mut options = SvgExportOptions::default().with_canvas_background(bg);
        options.grid_major_color = Rgba8::rgba(40, 90, 140, 90);
        let svg = export_svg_with(
            &store,
            &view,
            &options,
            &SvgExportCallbacks::new().with_style_resolver(&|_| {
                SvgEdgeStyle::from(
                    EdgeInkStyle::new()
                        .with_markers(EdgeMarkerKind::CircleOpen, EdgeMarkerKind::DiamondOpen)
                        .with_halo(EdgeHalo::new(Rgba8::from_hex(0x60a5fa))),
                )
            }),
        );
        let tile = svg
            .split_once("<pattern ")
            .unwrap()
            .1
            .split_once("</pattern>")
            .unwrap()
            .0;
        let dots: Vec<_> = elements(tile, "circle").collect();
        assert_eq!(dots.len(), 8 + usize::from(major_radius > 0.));
        for x in [16, 48, 80] {
            for y in [16, 48, 80] {
                let at: Vec<_> = dots
                    .iter()
                    .filter(|e| attr(e, "cx") == x.to_string() && attr(e, "cy") == y.to_string())
                    .collect();
                let r = if x == 16 && y == 16 { major_radius } else { 1. };
                assert_eq!(at.len(), usize::from(r > 0.));
                if r > 0. {
                    assert_eq!(attr(at[0], "r"), r.to_string());
                }
            }
        }
        let group = svg.split_once("<g mask=\"url(#jf-").unwrap().1;
        let (masked, after) = group.split_once("</g>\n<g data-marker-start").unwrap();
        assert!(
            masked.contains("-open)")
                && masked.contains("data-edge=")
                && masked.contains("data-halo=")
        );
        assert!(after.contains("data-marker-end"));
        save("open-grid", &svg);
    }
}

#[test]
fn resolved_source_marker_controls_port_backoff_and_solid_beats_reference_dash() {
    for authored in [EdgeMarkerKind::None, EdgeMarkerKind::Bar] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(0., 0.));
        let b = g.add_node(card(310., 0.));
        let port = g.add_port(Port::new(a, "out", PortDirection::Out));
        g.add_edge(
            Edge::with_anchors(
                a,
                EdgeAnchor::Port(port),
                b,
                EdgeAnchor::side(HandlePosition::Left),
                (),
            )
            .with_route(EdgeRoute::Straight)
            .with_kind(EdgeKind::Reference)
            .with_source_marker(authored),
        );
        let mut view = CanvasView::new();
        view.sync_graph(&g);
        view.set_node_geometry(
            &g,
            a,
            view.node_rect(&g, a).unwrap(),
            Some(&[MeasuredPort {
                id: port,
                side: HandlePosition::Right,
                rect_in_node: CanvasRect::new(
                    CanvasPoint::new(60., 20.),
                    CanvasSize::new(10., 10.),
                ),
            }]),
            MeasurementKind::Canonical,
        );
        let render = |style: EdgeInkStyle| {
            export_svg_with(
                &g,
                &view,
                &SvgExportOptions::default(),
                &SvgExportCallbacks::new().with_style_resolver(&|_| SvgEdgeStyle::from(style)),
            )
        };
        assert!(render(EdgeInkStyle::new()).contains("stroke-dasharray"));
        let style = EdgeInkStyle::new().with_solid().with_cap(StrokeCap::Butt);
        let plain = render(style.with_source_marker(EdgeMarkerKind::None));
        let marked = render(style.with_source_marker(EdgeMarkerKind::Bar));
        assert!(!plain.contains("data-marker-start") && !plain.contains("stroke-dasharray"));
        assert!(marked.contains("data-marker-start"));
        let start = |svg: &str| polygons(svg, "data-edge=")[0][0];
        // A 20 px inset plus the scene's 1.5 px border clearance and the bar chord.
        near(
            start(&marked) - start(&plain),
            21.5 + marker_metrics(EdgeMarkerKind::Bar, 1., 1.).shaft_trim_px,
        );
    }
}
