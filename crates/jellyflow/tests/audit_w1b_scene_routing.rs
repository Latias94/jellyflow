//! Scene, routing, and SVG regression contracts.
#![forbid(unsafe_code)]
use jellyflow::*;
fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(20., 20.))
}
fn wire(a: NodeId, b: NodeId) -> Edge {
    Edge::with_anchors(
        a,
        EdgeAnchor::side(HandlePosition::Right),
        b,
        EdgeAnchor::side(HandlePosition::Left),
        (),
    )
    .with_route(EdgeRoute::Straight)
    .with_target_marker(EdgeMarkerKind::None)
}
fn synced(graph: Graph) -> (GraphStore, CanvasView) {
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    (store, view)
}
#[test]
fn extreme_finite_controls_and_labels() {
    for y in [-2e38, 2e38] {
        let ends = EdgePosition {
            source: EdgeEndpointPosition {
                point: CanvasPoint::new(-2e38, 2e38),
                position: HandlePosition::Right,
            },
            target: EdgeEndpointPosition {
                point: CanvasPoint::new(2e38, y),
                position: HandlePosition::Left,
            },
        };
        for route in [
            EdgeRoute::Straight,
            EdgeRoute::orthogonal(),
            EdgeRoute::smooth_step(),
            EdgeRoute::polyline(),
            EdgeRoute::mindmap_branch(),
            EdgeRoute::MindmapBranch {
                curvature: 0.95,
                underline: true,
            },
        ] {
            let path = resolve_edge_path(route, ends).unwrap();
            assert!(path.is_finite(), "{route:?}");
        }
        let path = resolve_edge_path_ex(
            EdgeRoute::polyline_rounded(8.),
            ends,
            &[CanvasPoint::new(2e38, 2e38)],
            0.,
        )
        .unwrap();
        assert!(path.is_finite());
    }
}
#[test]
fn rounded_staircase_tail_retains_curvature() {
    let points: Vec<_> = (0..=300)
        .map(|i| CanvasPoint::new(((i + 1) / 2) as f32 * 40., (i / 2) as f32 * 40.))
        .collect();
    let ep = |point| EdgeEndpointPosition {
        point,
        position: HandlePosition::Right,
    };
    let path = resolve_edge_path_ex(
        EdgeRoute::polyline_rounded(12.),
        EdgePosition {
            source: ep(points[0]),
            target: ep(points[300]),
        },
        &points[1..300],
        0.,
    )
    .unwrap();
    let fine = flatten_edge_path(&path, EdgeFlattenOptions::new(0.1)).unwrap();
    let query = flatten_edge_path(&path, Default::default()).unwrap();
    assert!(fine.segments.len() > 1200);
    for segment in fine.segments.iter().rev().take(16) {
        assert!(
            flattened_edge_distance(&query, segment.to)
                .unwrap()
                .unwrap()
                <= 0.76
        );
    }
}
#[test]
fn many_polyline_labels_sample_vertices_and_segment_interiors_in_slot_order() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(-20., -10.));
    let b = graph.add_node(card(12288., -10.));
    // Each of the 4096 alternating segments is exactly five units long.
    let points = (1..4096)
        .map(|i| CanvasPoint::new(3. * i as f32, 4. * (i % 2) as f32))
        .collect();
    let mut edge = wire(a, b)
        .with_route(EdgeRoute::polyline())
        .with_waypoints(points)
        .with_label("primary")
        .with_label_progress(1.);
    for i in (0..256).rev() {
        let progress = (i * 16) as f32 / 4096.;
        for t in [progress, progress + 1.5 / 4096.] {
            edge = edge.with_extra_label(
                EdgeLabel::new("extra").with_placement(EdgeLabelPlacement::along_path(t)),
            );
        }
    }
    let id = graph.add_edge(edge);
    let (store, mut view) = synced(graph);
    let anchors = &view.resolve_edge_route(&store, id).unwrap().label_anchors;
    assert_eq!(anchors[0].point, CanvasPoint::new(12288., 0.));
    for i in 0..256 {
        let x = (255 - i) as f32 * 48.;
        let vertex = anchors[1 + 2 * i];
        let interior = anchors[2 + 2 * i];
        assert_eq!(vertex.point, CanvasPoint::new(x, 0.));
        assert_eq!(vertex.tangent, CanvasPoint::new(0.6, 0.8));
        assert_eq!(interior.point, CanvasPoint::new(x + 4.5, 2.));
        assert_eq!(interior.tangent, CanvasPoint::new(0.6, -0.8));
    }
}
#[test]
fn thick_wire_reaches_view_and_svg_gradients_follow_the_turns() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(-20., -10.));
    let b = graph.add_node(card(100., -10.));
    let edge = graph.add_edge(
        wire(a, b)
            .with_route(EdgeRoute::polyline())
            .with_waypoints(vec![
                CanvasPoint::new(0., 100.),
                CanvasPoint::new(100., 100.),
            ]),
    );
    let c = graph.add_node(card(10., -60.));
    let d = graph.add_node(card(300., -60.));
    let thick = graph.add_edge(wire(c, d));
    let (store, mut view) = synced(graph);
    let plan = view.build_edge_paint_plan(&store, ViewSize::new(400., 300.), &Default::default());
    assert!(
        plan.resting_edges
            .iter()
            .any(|item| item.authored_edge() == Some(thick))
    );
    let mut options = RenderLayoutOptions::default().with_viewport_size(ViewSize::new(400., 300.));
    options.edge_paint_margin_px = 64.;
    let layout =
        view.build_render_layout_plan(&store, &Default::default(), &Default::default(), options);
    assert!(layout.visible_edges.contains(&thick));
    let mut engine = CanvasEngine::default();
    let mut mount = MountPlan::default();
    mount.set_edge_paint_margin_px(64.);
    engine.begin_frame_into(&store, ViewSize::new(400., 300.), &mut mount);
    assert!(mount.visible_edges.contains(&thick));
    let style = |item: &EdgePaintItem| {
        if item.authored_edge() == Some(edge) {
            SvgEdgeStyle::new().with_gradient("red", "blue")
        } else {
            SvgEdgeStyle::new().with_stroke_width(128.)
        }
    };
    let svg = export_svg_with(
        &store,
        &view,
        &SvgExportOptions::new(),
        &SvgExportCallbacks::new().with_edge_style(&style),
    );
    // Three axial bands and two round join fans, each at constant progress.
    assert_eq!(svg.matches("<linearGradient ").count(), 5);
    for axis in [
        r#"x1="0" y1="0" x2="0" y2="300""#,
        r#"x1="-100" y1="100" x2="200" y2="100""#,
        r#"x1="100" y1="300" x2="100" y2="0""#,
    ] {
        assert!(svg.contains(axis), "{svg}");
    }
}
#[test]
fn crop_keeps_the_full_layout_label_position() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(0., 90.));
    let b = graph.add_node(card(380., 90.));
    graph.add_node(card(190., 90.));
    graph.add_edge(wire(a, b).with_label("avoid"));
    let (store, view) = synced(graph);
    let render = |options| {
        let svg = export_svg(&store, &view, &options);
        svg.split("data-edge-label")
            .nth(1)
            .expect("visible label")
            .split("</g>")
            .next()
            .unwrap()
            .to_owned()
    };
    let full = render(SvgExportOptions::new());
    let crop = CanvasRect::new(CanvasPoint::new(100., 40.), CanvasSize::new(200., 47.));
    assert_eq!(
        full,
        render(SvgExportOptions::new().with_scope(SvgExportScope::rect(crop)))
    );
}
#[test]
fn svg_fork_opacity_and_underline_knockouts() {
    let mut graph = Graph::new();
    let root = graph.add_node(card(0., 120.));
    let [a, b] = [50., 200.].map(|y| {
        graph.add_node(
            card(240., y)
                .with_branch_parent(root, y as i64)
                .with_branch_side(BranchSide::Right),
        )
    });
    graph.add_edge(wire(a, b).with_label("x").with_label_placement(
        EdgeLabelPlacement::canvas_point(CanvasPoint::new(258., 70.)),
    ));
    let (store, mut view) = synced(graph);
    view.set_structural_connectors(StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::fork_spine(),
        BranchAttachment::BottomUnderline {
            baseline_ratio: None,
            min_depth: 0,
            inset_px: 0.,
        },
    ));
    view.sync_graph(&store);
    let svg = export_svg_with(
        &store,
        &view,
        &SvgExportOptions::new().with_font_size(5.),
        &SvgExportCallbacks::new().with_edge_style(&|_| SvgEdgeStyle::new().with_opacity(0.5)),
    );
    assert!(svg.contains(&format!("jf-structural-{a}-labels")), "{svg}");
    let wing = svg.split(r#"<g opacity="0.5">"#).nth(1).unwrap();
    assert!(wing.matches("data-trunk").count() >= 2);
    assert!(wing.contains(r#"-ink" opacity="1""#));
}
#[test]
fn motion_keeps_hull_extents_and_clearing_releases_both_snapshot_forms() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(-200., -200.).with_is_container(true));
    graph.add_node(card(-200., -200.).with_container(parent));
    let other = graph.add_node(card(30., 30.));
    let store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let size = ViewSize::new(500., 500.);
    engine.begin_frame_into(&store, size, &mut mount);
    engine.finish_frame_into(&store, &mut mount, &[], &mut frame);
    engine.set_container_hull(parent, Some(HullOptions::new(40., 8.)));
    engine.begin_frame_into(&store, size, &mut mount);
    engine.finish_frame_into(&store, &mut mount, &[], &mut frame);
    let mut motion = InteractionPresentation::default();
    let world = |p: &InteractionPresentation| {
        MiniMapProjection::world_bounds(&store, engine.view(), p, size).unwrap()
    };
    let resting = world(&motion);
    motion
        .node_visual_overrides
        .insert(other, CanvasPoint::new(50., 60.));
    assert_eq!(resting, world(&motion));
    assert!(frame.container_hull(parent).is_some());
    let copy = frame.hit_plan.clone();
    frame.clear();
    assert!(frame.container_hull(parent).is_none());
    drop(copy);
    engine.begin_frame_into(&store, size, &mut mount);
    engine.finish_frame_into(&store, &mut mount, &[], &mut frame);
    assert!(frame.container_hull(parent).is_some());
    frame.clear();
    assert!(frame.container_hull(parent).is_none());
}
#[test]
fn one_folded_endpoint_preserves_the_other_port_inset() {
    let mut graph = Graph::new();
    let parent = graph.add_node(
        card(0., 0.)
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    let child = graph.add_node(card(0., 0.).with_container(parent));
    let target = graph.add_node(card(400., 0.));
    let port = graph.add_port(Port::new(target, "in", PortDirection::In));
    let id = graph.add_edge(
        Edge::with_anchors(
            child,
            EdgeAnchor::side(HandlePosition::Right),
            target,
            EdgeAnchor::port(port),
            (),
        )
        .with_route(EdgeRoute::Straight),
    );
    let (store, mut view) = synced(graph);
    let rect = view.node_rect(&store, target).unwrap();
    view.set_node_geometry(
        &store,
        target,
        rect,
        Some(&[MeasuredPort {
            id: port,
            side: HandlePosition::Left,
            rect_in_node: CanvasRect::new(CanvasPoint::new(5., 8.), CanvasSize::new(4., 4.)),
        }]),
        MeasurementKind::Canonical,
    );
    let plan = view.build_edge_paint_plan_for_edges(&store, &Default::default(), &[id]);
    let edge = &plan.resting_edges[0];
    assert_eq!(edge.effective_source, parent);
    assert_eq!(edge.target_marker_backoff_px, 6.5);
    assert_eq!(edge.source_marker_backoff_px, 0.);
    let svg = export_svg_with(
        &store,
        &view,
        &SvgExportOptions::new(),
        &SvgExportCallbacks::new().with_edge_style(&|edge| {
            assert_eq!(edge.target_marker_backoff_px, 6.5);
            SvgEdgeStyle::new()
        }),
    );
    assert!(svg.contains("data-marker-end"));
}
struct Counted(GraphStore, std::cell::Cell<usize>);
impl GraphSource for Counted {
    fn source_id(&self) -> GraphId {
        self.0.source_id()
    }
    fn revisions(&self) -> Option<GraphRevisions> {
        Some(self.0.revisions())
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.0.node(id)
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.0.edge(id)
    }
    fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
        self.0.for_each_node(f)
    }
    fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.1.set(self.1.get() + 1);
        self.0.for_each_edge(f)
    }
}
#[test]
fn minimap_deduplicates_motion_and_skips_zero_edge_pass() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(0., 0.));
    let b = graph.add_node(card(300., 0.));
    graph.add_edge(wire(a, b));
    let source = Counted(GraphStore::new(graph), Default::default());
    let mut engine = CanvasEngine::default();
    let size = ViewSize::new(600., 400.);
    engine.begin_frame_into(&source, size, &mut MountPlan::default());
    let projection = MiniMapProjection::build(
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(600., 400.)),
        ViewRect::new(ViewPoint::default(), size),
        0.,
    )
    .unwrap();
    let mut p = InteractionPresentation::default();
    p.node_visual_overrides.insert(a, CanvasPoint::new(10., 0.));
    p.node_visual_overrides
        .insert(b, CanvasPoint::new(350., 0.));
    let mut options = MiniMapOptions::default();
    options.max_edges = Some(0);
    source.1.set(0);
    engine.build_minimap_scene_cached(&source, &p, size, projection, options);
    assert_eq!(source.1.get(), 0);
    options.max_edges = Some(10);
    let before = engine
        .build_minimap_scene_cached(&source, &p, size, projection, options)
        .clone();
    p.node_visual_overrides.remove(&b);
    p.node_size_overrides.insert(a, CanvasSize::new(20., 20.));
    let after = engine
        .build_minimap_scene_cached(&source, &p, size, projection, options)
        .clone();
    assert_ne!(before.edges, after.edges);
    assert_eq!(
        after,
        build_minimap_scene(&source, engine.view(), &p, size, projection, options)
    );
    source.1.set(0);
    engine.build_minimap_scene_cached(&source, &p, size, projection, options);
    assert_eq!(source.1.get(), 0);
}
