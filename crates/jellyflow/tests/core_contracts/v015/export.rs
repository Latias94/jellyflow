use super::*;

#[test]
fn svg_export_is_deterministic_escaped_and_uses_exact_rounded_paths_and_labels() {
    let mut graph: Graph = Graph::new();
    let source = graph.add_node(card(1, 80.0, 120.0));
    let target = graph.add_node(card(2, 560.0, 280.0));
    let edge = graph.add_edge(
        Edge::between_nodes(source, target)
            .with_id(EdgeId::from_u64(1))
            .with_label("A < B & \"quoted\"")
            .with_extra_label(
                EdgeLabel::new("second > label")
                    .with_placement(EdgeLabelPlacement::canvas_point(point(500.0, 400.0))),
            )
            .with_source_marker(EdgeMarkerKind::CircleOpen)
            .with_target_marker(EdgeMarkerKind::ArrowClosed),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    view.set_derived_edge_routes(
        &store,
        [
            DerivedEdgeRoute::new(edge, vec![point(360.0, 150.0), point(360.0, 310.0)])
                .with_border_radius(18.0)
                .with_label_center(Some(point(360.0, 230.0))),
        ],
    );
    let before = view.scene_rev();
    let options = SvgExportOptions::new()
        .with_padding(30.0)
        .with_background(Some("#ffffff".into()))
        .with_stroke_color("#334155")
        .with_card_fill("#fafafa")
        .with_card_stroke("#aabbcc")
        .with_container_fill("#eeeeff")
        .with_container_stroke("#778899")
        .with_text_color("#102030")
        .with_font_family("Test & Font")
        .with_font_size(16.0);
    let svg = export_svg_with_callbacks(
        &store,
        &view,
        &options,
        |id, _| format!("Node <{id}> & \"label\""),
        None,
    );
    assert_eq!(view.scene_rev(), before);
    assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox="));
    assert!(svg.contains("&lt;") && svg.contains("&amp;") && svg.contains("&quot;"));
    assert!(svg.contains("font-family=\"Test &amp; Font\""));
    assert!(svg.contains("data-marker-start=\"circle-open\""));
    assert!(svg.contains("data-marker-end=\"arrow-closed\""));
    assert!(svg.contains("<tspan x=\"360\" y=\"230\">"));
    assert!(svg.contains("second &gt; label"));
    let path = &view.resolve_edge_route(&store, edge).unwrap().path;
    let mut data = String::new();
    use std::fmt::Write;
    for command in &path.commands {
        match command {
            PathCommand::MoveTo(point) => write!(data, "M{} {}", point.x, point.y),
            PathCommand::LineTo(point) => write!(data, "L{} {}", point.x, point.y),
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => write!(
                data,
                "C{} {} {} {} {} {}",
                control1.x, control1.y, control2.x, control2.y, to.x, to.y
            ),
        }
        .unwrap();
    }
    assert!(data.contains('C'));
    // Endpoint trimming must leave the interior rounded bends exact.
    let bends = &data[data.find('C').unwrap()..data.rfind('L').unwrap()];
    assert!(svg.contains(bends));
    assert!(svg.contains("data-marker-start=\"circle-open\" stroke=\"#334155\" fill=\"#ffffff\""));
    assert_eq!(
        svg,
        export_svg_with_callbacks(
            &store,
            &view,
            &options,
            |id, _| format!("Node <{id}> & \"label\""),
            None
        )
    );
    if let Ok(path) = std::env::var("JELLYFLOW_SVG_ARTIFACT") {
        let svg = export_svg_with_callbacks(
            &store,
            &view,
            &options,
            |id, _| {
                if id == source {
                    "Input <A>".into()
                } else {
                    "Output & B".into()
                }
            },
            None,
        );
        std::fs::write(path, svg).unwrap();
    }
}

#[test]
fn svg_export_honors_folded_containers_hulls_and_structural_connectors() {
    let mut graph: Graph = Graph::new();
    let container = graph.add_node(
        card(1, 300.0, 250.0)
            .with_is_container(true)
            .with_origin((0.5, 0.5))
            .with_fixed_size(CanvasSize::new(500.0, 400.0)),
    );
    let parent = graph.add_node(card(2, 100.0, 160.0).with_container(container));
    let child = graph.add_node(
        card(3, 400.0, 240.0)
            .with_container(container)
            .with_branch_parent(parent, 0),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::orthogonal()));
    view.sync_graph(&store);
    view.set_container_hull(container, Some(HullOptions::new(20.0, 12.0)));
    let options = SvgExportOptions::default();
    let svg = export_svg(&store, &view, &options);
    assert!(svg.contains(&format!("data-structural=\"{child}\"")));
    assert!(svg.contains(&format!("data-hull=\"{container}\"")));
    assert!(svg.contains('C'));
    if let Ok(path) = std::env::var("JELLYFLOW_SVG_ARTIFACT") {
        std::fs::write(
            std::path::Path::new(&path).with_file_name("containers-expanded.svg"),
            &svg,
        )
        .unwrap();
    }
    view.set_view_container_collapsed(&store, container, Some(true));
    let svg = export_svg(&store, &view, &options);
    assert!(svg.contains("x=\"50\" y=\"50\" width=\"500\" height=\"44\""));
    assert!(!svg.contains("data-hull"));
    assert!(!svg.contains("data-structural"));
    assert!(!svg.contains(&format!("data-node=\"{parent}\"")));
    assert!(!svg.contains(&format!("data-node=\"{child}\"")));
    if let Ok(path) = std::env::var("JELLYFLOW_SVG_ARTIFACT") {
        std::fs::write(
            std::path::Path::new(&path).with_file_name("container-folded.svg"),
            &svg,
        )
        .unwrap();
    }
}

#[test]
fn svg_options_callbacks_empty_graph_and_invalid_numbers_stay_well_formed() {
    let mut graph: Graph = Graph::new();
    graph.add_node(card(1, 0.0, 0.0));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let options = SvgExportOptions::default()
        .with_edges(false)
        .with_labels(false)
        .with_hulls(false)
        .with_padding(f32::NAN)
        .with_font_size(f32::INFINITY)
        .with_card_fill("red\" onload=\"bad");
    let svg = export_svg(&store, &view, &options);
    assert!(!svg.contains("<defs>") && !svg.contains("<text"));
    assert!(svg.contains("red&quot; onload=&quot;bad"));
    assert!(!svg.contains("NaN") && !svg.contains("inf"));
    let custom = |_: NodeId, _: CanvasRect, _: &NodeFacts<'_>| {
        Some("<circle data-custom=\"yes\" r=\"10\"/>".into())
    };
    let svg = export_svg_with_callbacks(
        &store,
        &view,
        &options,
        |_, _| "unused".into(),
        Some(&custom),
    );
    assert!(svg.contains("data-custom=\"yes\""));
    assert!(!svg.contains("<rect"));
    let empty = GraphStore::new(Graph::<(), (), ()>::new());
    let svg = export_svg(&empty, &CanvasView::new(), &SvgExportOptions::default());
    assert!(svg.contains("viewBox=\"-24 -24 49 49\""));
    assert!(svg.ends_with("</svg>\n"));
}
