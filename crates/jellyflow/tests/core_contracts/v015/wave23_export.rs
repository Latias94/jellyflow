use std::cell::Cell;

use jellyflow::*;

fn point(x: f32, y: f32) -> CanvasPoint {
    CanvasPoint::new(x, y)
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> CanvasRect {
    CanvasRect::new(point(x, y), CanvasSize::new(width, height))
}

fn card(id: u64, x: f32, y: f32) -> Node {
    Node::new("default label", point(x, y), ())
        .with_id(NodeId::from_u64(id))
        .with_fixed_size(CanvasSize::new(100.0, 60.0))
}

fn fixture() -> (GraphStore, CanvasView, [NodeId; 2], EdgeId) {
    let mut graph: Graph = Graph::new();
    let source = graph.add_node(card(1, 0.0, 100.0));
    let target = graph.add_node(card(2, 500.0, 100.0));
    let edge = graph.add_edge(
        Edge::with_anchors(
            source,
            EdgeAnchor::side(HandlePosition::Right),
            target,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_id(EdgeId::from_u64(10))
        .with_route(EdgeRoute::Straight),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    (store, view, [source, target], edge)
}

fn attribute<'a>(element: &'a str, name: &str) -> &'a str {
    let (_, tail) = element.split_once(&format!(" {name}=\"")).unwrap();
    tail.split_once('"').unwrap().0
}

fn root_bounds(svg: &str) -> CanvasRect {
    let numbers: Vec<f32> = attribute(svg, "viewBox")
        .split_whitespace()
        .map(|part| part.parse().unwrap())
        .collect();
    rect(numbers[0], numbers[1], numbers[2], numbers[3])
}

fn edge_element(svg: &str, edge: EdgeId) -> &str {
    let (_, tail) = svg
        .split_once(&format!("<g id=\"jf-edge-{edge}-ink\""))
        .unwrap();
    tail.split_once("</g>").unwrap().0
}

fn pill_rects(svg: &str) -> Vec<CanvasRect> {
    svg.split("<g data-edge-label=")
        .skip(1)
        .map(|tail| {
            let (_, tail) = tail.split_once("<rect").unwrap();
            let pill = tail.split_once("/>").unwrap().0;
            rect(
                attribute(pill, "x").parse().unwrap(),
                attribute(pill, "y").parse().unwrap(),
                attribute(pill, "width").parse().unwrap(),
                attribute(pill, "height").parse().unwrap(),
            )
        })
        .collect()
}

#[test]
fn string_node_svg_suppresses_labels_and_keeps_global_opt_in() {
    let (store, view, _, _) = fixture();
    let calls = Cell::new(0);
    let label = |_: NodeId, _: &NodeFacts<'_>| {
        calls.set(calls.get() + 1);
        "Built-in <label>".to_owned()
    };
    let custom = |_: NodeId, _: CanvasRect, _: &NodeFacts<'_>| {
        Some("<path data-custom=\"body\" d=\"M0 0L1 1\"/>".into())
    };
    let options = SvgExportOptions::new().with_edges(false);
    let svg = export_svg_with_callbacks(&store, &view, &options, label, Some(&custom));
    assert_eq!(calls.get(), 0);
    assert_eq!(svg.matches("data-custom=\"body\"").count(), 2);
    assert!(!svg.contains("<text") && !svg.contains("<rect"));

    let options = options.with_custom_node_labels(true);
    let svg = export_svg_with_callbacks(&store, &view, &options, label, Some(&custom));
    assert_eq!(calls.get(), 2);
    assert_eq!(svg.matches("Built-in &lt;label&gt;").count(), 2);
    let svg = export_svg_with_callbacks(
        &store,
        &view,
        &options.with_labels(false),
        label,
        Some(&custom),
    );
    assert!(!svg.contains("<text"));
    assert_eq!(calls.get(), 2);
}

#[test]
fn typed_override_selects_its_label_and_falls_back_to_string_or_card() {
    let (store, view, [source, target], _) = fixture();
    let legacy_calls = Cell::new(0);
    let legacy = |_: NodeId, _: CanvasRect, _: &NodeFacts<'_>| {
        legacy_calls.set(legacy_calls.get() + 1);
        Some("<circle data-legacy=\"yes\" r=\"4\"/>".into())
    };
    let replacement = |id: NodeId, _: CanvasRect, _: &NodeFacts<'_>| {
        (id == source).then(|| SvgNodeOverride::with_default_label("<g data-new=\"yes\"/>"))
    };
    let label = |id: NodeId, _: &NodeFacts<'_>| format!("Label {id}");
    let callbacks = SvgExportCallbacks::new()
        .with_node_label(&label)
        .with_node_override(&replacement);
    let options = SvgExportOptions::new().with_edges(false);
    let svg = export_svg_with(&store, &view, &options, &callbacks.with_node_svg(&legacy));
    assert!(svg.contains("data-new=\"yes\""));
    assert!(svg.contains("data-legacy=\"yes\""));
    assert!(svg.contains(&format!("Label {source}")));
    assert!(!svg.contains(&format!("Label {target}")));
    assert_eq!(legacy_calls.get(), 1);

    let svg = export_svg_with(&store, &view, &options, &callbacks);
    assert!(svg.contains(&format!("Label {target}")));
    let svg = export_svg_with(&store, &view, &options.with_labels(false), &callbacks);
    assert!(!svg.contains("<text"));
    assert_eq!(
        SvgNodeOverride::from(String::from("<g/>")),
        SvgNodeOverride::replace("<g/>")
    );
    assert!(!SvgNodeOverride::from(String::from("<g/>")).draw_default_label);
    assert!(SvgNodeOverride::with_default_label("<g/>").draw_default_label);
}

#[test]
fn custom_overflow_and_long_node_labels_are_visible_in_the_crop() {
    let (store, view, [source, _], _) = fixture();
    let crop = rect(210.0, 100.0, 40.0, 60.0);
    let replacement = |id: NodeId, _: CanvasRect, _: &NodeFacts<'_>| {
        (id == source).then(|| {
            SvgNodeOverride::new("<circle data-overflow=\"yes\" cx=\"230\" cy=\"130\" r=\"10\"/>")
                .with_bounds(rect(220.0, 120.0, 20.0, 20.0))
        })
    };
    let options = SvgExportOptions::new()
        .with_edges(false)
        .with_padding(0.0)
        .with_scope(SvgExportScope::rect(crop));
    assert_eq!(options.scope, SvgExportScope::CanvasRect(crop));
    let svg = export_svg_with(
        &store,
        &view,
        &options,
        &SvgExportCallbacks::new().with_node_override(&replacement),
    );
    assert_eq!(root_bounds(&svg), crop);
    assert!(svg.contains("data-overflow=\"yes\""));

    let label = |id: NodeId, _: &NodeFacts<'_>| {
        if id == source {
            "W".repeat(50)
        } else {
            String::new()
        }
    };
    let svg = export_svg_with_callbacks(&store, &view, &options, label, None);
    assert!(svg.contains(&format!("data-node=\"{source}\"")));
    assert!(svg.contains(&"W".repeat(50)));
}

#[test]
fn layers_follow_native_z_bands_and_receive_padded_bounds() {
    let mut graph: Graph = Graph::new();
    let backdrop = graph.add_node(card(1, -20.0, 80.0).with_z_index(-2));
    let foreground = graph.add_node(
        card(2, 500.0, 100.0)
            .with_is_container(true)
            .with_z_index(3),
    );
    let edge = graph.add_edge(Edge::between_nodes(backdrop, foreground));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let host_bounds = rect(-100.0, -50.0, 800.0, 350.0);
    view.set_extra_content_bounds(Some(host_bounds));
    let behind_bounds = Cell::new(None);
    let above_bounds = Cell::new(None);
    let behind = |bounds: CanvasRect| {
        behind_bounds.set(Some(bounds));
        "<g data-host=\"behind\"/>".into()
    };
    let above = |bounds: CanvasRect| {
        above_bounds.set(Some(bounds));
        "<g data-host=\"above\"/>".into()
    };
    let callbacks = SvgExportCallbacks::new()
        .with_backdrop_svg(&behind)
        .with_foreground_svg(&above);
    let svg = export_svg_with(&store, &view, &SvgExportOptions::new(), &callbacks);
    let positions = [
        svg.find("data-host=\"behind\"").unwrap(),
        svg.find(&format!("data-node=\"{backdrop}\"")).unwrap(),
        svg.find(&format!("data-edge=\"{edge}\"")).unwrap(),
        svg.find(&format!("data-node=\"{foreground}\"")).unwrap(),
        svg.find("data-layer=\"edge-labels\"").unwrap(),
        svg.find("data-host=\"above\"").unwrap(),
    ];
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(behind_bounds.get(), Some(root_bounds(&svg)));
    assert_eq!(above_bounds.get(), behind_bounds.get());
    assert!(root_bounds(&svg).contains_rect(host_bounds.expand(24.0).unwrap()));
}

#[test]
fn selection_includes_explicit_and_induced_edges() {
    let (store, mut view, [source, target], edge) = fixture();
    view.set_extra_content_bounds(Some(rect(-9000.0, -9000.0, 20000.0, 20000.0)));
    let options = SvgExportOptions::new()
        .with_padding(0.0)
        .with_scope(SvgExportScope::Selection);
    let empty = export_svg(&store, &view, &options);
    assert_eq!(root_bounds(&empty), rect(0.0, 0.0, 1.0, 1.0));
    assert!(!empty.contains("data-node=") && !empty.contains("data-edge="));
    view.selection_mut()
        .select_node(source, SelectionMode::Replace);
    let svg = export_svg(&store, &view, &options);
    assert!(svg.contains(&format!("data-node=\"{source}\"")));
    assert!(!svg.contains(&format!("data-node=\"{target}\"")));
    assert!(!svg.contains("data-edge="));
    assert!(root_bounds(&svg).size.width < 200.0);

    view.selection_mut().select_node(target, SelectionMode::Add);
    let svg = export_svg(&store, &view, &options);
    assert!(svg.contains(&format!("data-edge=\"{edge}\"")));

    view.selection_mut()
        .select_edge(edge, SelectionMode::Replace);
    let svg = export_svg(&store, &view, &options);
    assert!(svg.contains(&format!("data-edge=\"{edge}\"")));
    assert!(!svg.contains("data-node="));
    assert!(root_bounds(&svg).left() > 90.0 && root_bounds(&svg).right() < 510.0);
    let svg = export_svg(&store, &view, &options.with_edges(false));
    assert_eq!(root_bounds(&svg), rect(0.0, 0.0, 1.0, 1.0));
}

#[test]
fn rectangle_crop_keeps_crossing_wires_and_clips_graph_and_host_layers() {
    let (store, view, _, edge) = fixture();
    let crop = rect(200.0, 90.0, 120.0, 80.0);
    let received = Cell::new(None);
    let behind = |bounds: CanvasRect| {
        received.set(Some(bounds));
        "<path data-host=\"behind\" d=\"M-999 0L999 0\"/>".into()
    };
    let above = |_: CanvasRect| "<g data-host=\"above\"/>".into();
    let options = SvgExportOptions::new()
        .with_scope(SvgExportScope::CanvasRect(crop))
        .with_labels(false)
        .with_padding(7.0);
    let callbacks = SvgExportCallbacks::new()
        .with_backdrop_svg(&behind)
        .with_foreground_svg(&above);
    let svg = export_svg_with(&store, &view, &options, &callbacks);
    assert_eq!(root_bounds(&svg), crop.expand(7.0).unwrap());
    assert_eq!(received.get(), Some(root_bounds(&svg)));
    assert!(svg.contains(&format!("data-edge=\"{edge}\"")));
    assert!(!svg.contains("data-node="));
    assert!(svg.contains("<rect x=\"200\" y=\"90\" width=\"120\" height=\"80\""));
    let clipped = svg.find("<g clip-path=\"url(#jf-export-clip)\">").unwrap();
    assert!(clipped < svg.find("data-host=\"behind\"").unwrap());
    assert!(svg.find("data-host=\"above\"").unwrap() < svg.rfind("</g>").unwrap());
}

#[test]
fn viewport_unprojects_screen_size_and_all_visible_stays_camera_independent() {
    let (store, mut view, _, _) = fixture();
    let options = SvgExportOptions::new().with_padding(0.0);
    let before = export_svg(&store, &view, &options);
    view.set_viewport(ViewportTransform::new(point(-200.0, -80.0), 2.0).unwrap());
    assert_eq!(export_svg(&store, &view, &options), before);
    let options = options.with_scope(SvgExportScope::viewport(ViewSize::new(240.0, 160.0)));
    let svg = export_svg(&store, &view, &options);
    assert_eq!(root_bounds(&svg), rect(200.0, 80.0, 120.0, 80.0));
    assert!(svg.contains("jf-export-clip"));
    assert!(!svg.contains("data-node="));
}

#[test]
fn invalid_crops_are_empty_and_run_each_layer_hook_once() {
    let (store, view, _, _) = fixture();
    for scope in [
        SvgExportScope::CanvasRect(rect(f32::NAN, 0.0, 20.0, 20.0)),
        SvgExportScope::CanvasRect(rect(0.0, 0.0, 0.0, 20.0)),
        SvgExportScope::CanvasRect(rect(f32::MAX, 0.0, f32::MAX, 20.0)),
        SvgExportScope::Viewport(ViewSize::new(f32::INFINITY, 10.0)),
        SvgExportScope::Viewport(ViewSize::new(-1.0, 10.0)),
    ] {
        let calls = Cell::new(0);
        let layer = |_: CanvasRect| {
            calls.set(calls.get() + 1);
            "<g/>".into()
        };
        let options = SvgExportOptions::new().with_scope(scope).with_padding(0.0);
        let callbacks = SvgExportCallbacks::new()
            .with_backdrop_svg(&layer)
            .with_foreground_svg(&layer);
        let svg = export_svg_with(&store, &view, &options, &callbacks);
        assert_eq!(calls.get(), 2);
        assert!(!svg.contains("data-node=") && !svg.contains("data-edge="));
        assert!(!svg.contains("NaN") && !svg.contains("inf"));
        assert_eq!(root_bounds(&svg), rect(0.0, 0.0, 1.0, 1.0));
        assert!(svg.contains("display=\"none\""));
    }
}

#[test]
fn gradient_stroke_dash_and_markers_use_the_resolved_route() {
    let (mut store, mut view, [source, target], edge) = fixture();
    let mut graph = store.graph().clone();
    let row = graph.edges.get_mut(&edge).unwrap();
    row.source_marker = EdgeMarkerKind::CircleOpen;
    row.target_marker = EdgeMarkerKind::ArrowClosed;
    store.replace_graph(graph).unwrap();
    view.sync_graph(&store);
    let before = view.scene_rev();
    let style = |item: &EdgePaintItem| {
        assert_eq!((item.source, item.target), (source, target));
        SvgEdgeStyle::new()
            .with_gradient("#f97316", "#06b6d4")
            .with_stroke_width(4.0)
            .with_opacity(0.4)
            .with_dash_pattern([8.0, 4.0, 2.0])
            .with_dash_offset(3.25)
    };
    let callbacks = SvgExportCallbacks::new().with_edge_style(&style);
    let svg = export_svg_with(&store, &view, &SvgExportOptions::new(), &callbacks);
    let element = edge_element(&svg, edge);
    assert_eq!(attribute(element, "d"), "M107.2 130L493.2 130");
    assert_eq!(
        attribute(element, "stroke"),
        format!("url(#jf-edge-{edge}-gradient)")
    );
    assert_eq!(attribute(element, "stroke-width"), "4");
    assert_eq!(attribute(element, "opacity"), "0.4");
    assert_eq!(attribute(element, "stroke-dasharray"), "8 4 2");
    assert_eq!(attribute(element, "stroke-dashoffset"), "10.45");
    assert!(
        svg.contains(
            "gradientUnits=\"userSpaceOnUse\" x1=\"100\" y1=\"130\" x2=\"500\" y2=\"130\""
        )
    );
    assert!(svg.contains("stop-color=\"#f97316\"") && svg.contains("stop-color=\"#06b6d4\""));
    assert!(svg.contains("data-marker-start=\"circle-open\" stroke=\"#f97316\" fill=\"none\""));
    assert!(svg.contains("data-marker-end=\"arrow-closed\" stroke=\"none\" fill=\"#06b6d4\""));
    assert!(svg.contains("<circle cx=\"103.8\" cy=\"130\""));
    assert!(svg.contains("M500 130L490.5 134.5L490.5 125.5Z"));
    assert!(svg.contains(&format!("mask=\"url(#jf-edge-{edge}-open)\"")));
    assert!(!svg.contains("markerUnits=\"strokeWidth\""));
    assert_eq!(
        svg,
        export_svg_with(&store, &view, &SvgExportOptions::new(), &callbacks)
    );
    assert_eq!(view.scene_rev(), before);
}

#[test]
fn crow_foot_markers_export_open_tines_at_both_ends_and_in_styled_colors() {
    let (mut store, view, _, edge) = fixture();
    let mut graph = store.graph().clone();
    let row = graph.edges.get_mut(&edge).unwrap();
    row.source_marker = EdgeMarkerKind::CrowFoot;
    row.target_marker = EdgeMarkerKind::CrowFoot;
    store.replace_graph(graph).unwrap();
    let options = SvgExportOptions::new();
    let svg = export_svg(&store, &view, &options);
    let path = edge_element(&svg, edge);
    assert_eq!(attribute(path, "data-marker-start"), "crow-foot");
    assert_eq!(attribute(path, "d"), "M110.75 130L489.25 130");
    for y in [126, 130, 134] {
        assert!(svg.contains(&format!("M110 130L102 {y}")));
        assert!(svg.contains(&format!("M490 130L498 {y}")));
    }
    let style = |_: &EdgePaintItem| SvgEdgeStyle::new().with_gradient("navy", "teal");
    let svg = export_svg_with(
        &store,
        &view,
        &options,
        &SvgExportCallbacks::new().with_edge_style(&style),
    );
    for (end, color) in [("start", "navy"), ("end", "teal")] {
        assert!(svg.contains(&format!(
            "data-marker-{end}=\"crow-foot\" stroke=\"{color}\" fill=\"none\""
        )));
    }
}

#[test]
fn style_numbers_and_xml_attributes_are_sanitized() {
    let (store, view, _, edge) = fixture();
    let cases = [
        (
            f32::NAN,
            f32::INFINITY,
            [2.0, f32::NAN],
            f32::NAN,
            1.5,
            1.0,
            false,
        ),
        (-1.0, -2.0, [0.0, 0.0], 0.0, 1.5, 0.0, false),
        (
            f32::MAX,
            2.0,
            [2.0, -1.0],
            0.0,
            MAX_STROKE_WIDTH_PX,
            1.0,
            false,
        ),
        (2.0, 0.75, [0.0, 4.0], -1.5, 2.0, 0.75, true),
    ];
    for (width, opacity, dash, offset, expected_width, expected_opacity, dashed) in cases {
        let style = |_: &EdgePaintItem| {
            SvgEdgeStyle::new()
                .with_gradient("red\"&<", "blue\"&<")
                .with_stroke_width(width)
                .with_opacity(opacity)
                .with_dash_pattern(dash)
                .with_dash_offset(offset)
        };
        let svg = export_svg_with(
            &store,
            &view,
            &SvgExportOptions::new(),
            &SvgExportCallbacks::new().with_edge_style(&style),
        );
        let element = edge_element(&svg, edge);
        assert_eq!(
            attribute(element, "stroke-width").parse::<f32>().unwrap(),
            expected_width
        );
        assert_eq!(
            attribute(element, "opacity").parse::<f32>().unwrap(),
            expected_opacity
        );
        assert_eq!(element.contains("stroke-dasharray"), dashed);
        assert!(!svg.contains("NaN") && !svg.contains("inf"));
        assert!(svg.contains("red&quot;&amp;&lt;") && svg.contains("blue&quot;&amp;&lt;"));
    }
}

#[test]
fn optional_edge_style_fields_inherit_export_defaults_and_preserve_svg_dash_values() {
    let (store, view, _, edge) = fixture();
    let options = SvgExportOptions::dark().with_stroke_color("#123456");
    let mut overrides = SvgEdgeStyle::default();
    assert_eq!(overrides.stroke_color, None);
    assert_eq!(overrides.stroke_width, None);
    assert_eq!(overrides.dash_array, None);
    assert_eq!(overrides.opacity, None);
    assert_eq!(overrides.gradient_end_color, None);
    overrides.gradient_end_color = Some("#fedcba".into());
    overrides.dash_array = Some("5px, 3px".into());
    let style = |_: &EdgePaintItem| overrides.clone();
    let svg = export_svg_with(
        &store,
        &view,
        &options,
        &SvgExportCallbacks::new().with_edge_style(&style),
    );
    let element = edge_element(&svg, edge);
    assert_eq!(attribute(element, "stroke-width"), "1.5");
    assert_eq!(attribute(element, "opacity"), "1");
    assert_eq!(attribute(element, "stroke-dasharray"), "5px, 3px");
    assert!(svg.contains("<stop offset=\"0\" stop-color=\"#123456\"/>"));
    assert!(svg.contains("<stop offset=\"1\" stop-color=\"#fedcba\"/>"));

    overrides.stroke_color = Some("navy".into());
    overrides.stroke_width = Some(3.0);
    overrides.opacity = Some(0.6);
    overrides.gradient_end_color = None;
    let style = |_: &EdgePaintItem| overrides.clone().with_dash_array("5\" & 3");
    let svg = export_svg_with(
        &store,
        &view,
        &options,
        &SvgExportCallbacks::new().with_edge_style(&style),
    );
    let element = edge_element(&svg, edge);
    assert_eq!(attribute(element, "stroke"), "navy");
    assert_eq!(attribute(element, "stroke-width"), "3");
    assert_eq!(attribute(element, "opacity"), "0.6");
    // Unparseable CSS is explicitly solid for both native and tapered paths.
    assert!(!element.contains("stroke-dasharray"));
    assert!(!element.contains("5&quot;"));
}

#[test]
fn thick_strokes_enter_crops_and_expand_unclipped_selection_bounds() {
    let (mut store, mut view, _, edge) = fixture();
    let style = |_: &EdgePaintItem| SvgEdgeStyle::new().with_stroke_width(20.0);
    let callbacks = SvgExportCallbacks::new().with_edge_style(&style);
    let options = SvgExportOptions::new().with_padding(0.0);
    let crop = rect(200.0, 136.0, 100.0, 100.0);
    let scoped = options.clone().with_scope(SvgExportScope::CanvasRect(crop));
    assert!(!export_svg(&store, &view, &scoped).contains("data-edge="));
    let svg = export_svg_with(&store, &view, &scoped, &callbacks);
    assert!(svg.contains(&format!("data-edge=\"{edge}\"")));
    assert_eq!(root_bounds(&svg), crop);

    let marker_crop = options
        .clone()
        .with_scope(SvgExportScope::CanvasRect(rect(488.0, 123.0, 5.0, 5.0)));
    let svg = export_svg(&store, &view, &marker_crop);
    assert!(svg.contains(&format!("data-edge=\"{edge}\"")));
    assert!(edge_element(&svg, edge).contains("marker-end="));

    let mut graph = store.graph().clone();
    graph.edges.get_mut(&edge).unwrap().target_marker = EdgeMarkerKind::None;
    store.replace_graph(graph).unwrap();
    view.sync_graph(&store);
    view.selection_mut()
        .select_edge(edge, SelectionMode::Replace);
    let selected = options.with_scope(SvgExportScope::Selection);
    let svg = export_svg_with(&store, &view, &selected, &callbacks);
    assert_eq!(root_bounds(&svg), rect(90.0, 120.0, 420.0, 20.0));
}

#[test]
fn labels_settle_against_pinned_labels_cards_and_other_edges_and_knock_out_the_wire() {
    let (mut store, mut view, [source, target], edge) = fixture();
    let mut graph = store.graph().clone();
    let row = graph.edges.get_mut(&edge).unwrap();
    row.label = Some("Auto slot".into());
    row.extra_labels.push(
        EdgeLabel::new("Pinned slot")
            .with_placement(EdgeLabelPlacement::canvas_point(point(300.0, 130.0))),
    );
    let reverse = graph.add_edge(
        Edge::with_anchors(
            target,
            EdgeAnchor::side(HandlePosition::Left),
            source,
            EdgeAnchor::side(HandlePosition::Right),
            (),
        )
        .with_id(EdgeId::from_u64(11))
        .with_route(EdgeRoute::Straight)
        .with_label("Other edge"),
    );
    let blocker = graph.add_node(card(3, 250.0, 92.0));
    store.replace_graph(graph).unwrap();
    view.set_parallel_edge_spacing(0.0);
    view.sync_graph(&store);
    let card_rect = view.node_rect(&store, blocker).unwrap();
    let style = |_: &EdgePaintItem| {
        SvgEdgeStyle::new()
            .with_gradient("#f97316", "#06b6d4")
            .with_stroke_width(3.0)
            .with_dash_pattern([8.0, 4.0])
    };
    let callbacks = SvgExportCallbacks::new().with_edge_style(&style);
    let options = SvgExportOptions::dark().with_font_size(10.0);
    let svg = export_svg_with(&store, &view, &options, &callbacks);
    let pills = pill_rects(&svg);
    assert_eq!(pills.len(), 3);
    let pinned = pills[1].center().unwrap();
    assert!((pinned.x - 300.0).abs() < 0.001 && (pinned.y - 130.0).abs() < 0.001);
    for (slot, pill) in pills.iter().enumerate() {
        assert!(
            pills[slot + 1..]
                .iter()
                .all(|other| pill.intersection(*other).is_none())
        );
        if slot != 1 {
            assert!(pill.intersection(card_rect).is_none());
        }
    }
    for wire in [edge, reverse] {
        let mask = format!("jf-edge-{wire}-labels");
        assert_eq!(
            attribute(edge_element(&svg, wire), "mask"),
            format!("url(#{mask})")
        );
        let (_, definition) = svg.split_once(&format!("<mask id=\"{mask}\"")).unwrap();
        assert!(
            definition
                .split_once("</mask>")
                .unwrap()
                .0
                .contains("fill=\"black\"")
        );
        assert_eq!(
            attribute(edge_element(&svg, wire), "stroke-dasharray"),
            "8 4"
        );
    }
    let no_labels = export_svg_with(
        &store,
        &view,
        &options.clone().with_labels(false),
        &callbacks,
    );
    assert!(!no_labels.contains("<mask") && pill_rects(&no_labels).is_empty());
    assert!(svg.contains("fill=\"#0f172a\"") && svg.contains("fill=\"#f1f5f9\""));
    if let Ok(path) = std::env::var("JELLYFLOW_SVG_ARTIFACT") {
        let path = std::path::Path::new(&path).with_file_name("wave23-export.svg");
        std::fs::write(path, svg).unwrap();
    }
}

#[test]
fn pinned_labels_can_enter_a_crop_without_the_wire_and_keep_their_placement() {
    let (mut store, view, _, edge) = fixture();
    let mut graph = store.graph().clone();
    let row = graph.edges.get_mut(&edge).unwrap();
    row.label = Some("Outside crop".into());
    row.extra_labels.push(
        EdgeLabel::new("In crop")
            .with_placement(EdgeLabelPlacement::canvas_point(point(300.0, 400.0))),
    );
    store.replace_graph(graph).unwrap();
    let options = SvgExportOptions::new()
        .with_scope(SvgExportScope::CanvasRect(rect(260.0, 370.0, 80.0, 60.0)))
        .with_font_size(10.0);
    let svg = export_svg(&store, &view, &options);
    assert!(!svg.contains("data-edge=") && !svg.contains("Outside crop"));
    assert!(svg.contains(&format!("data-edge-label=\"{edge}\" data-label-slot=\"1\"")));
    assert_eq!(pill_rects(&svg)[0].center(), Some(point(300.0, 400.0)));
}

#[test]
fn summary_brackets_and_selected_fork_segments_respect_scope_and_folds() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(card(1, 0.0, 100.0));
    let near = graph.add_node(
        card(2, 300.0, 200.0)
            .with_branch_parent(parent, 1)
            .with_branch_side(BranchSide::Right),
    );
    let far = graph.add_node(
        card(3, 300.0, 800.0)
            .with_branch_parent(parent, 2)
            .with_branch_side(BranchSide::Right),
    );
    let summary = graph.add_node(
        card(4, 600.0, 400.0).with_branch_summary(BranchSummary::new(parent, [near, far])),
    );
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived(EdgeRoute::fork_spine()));
    view.sync_graph(&store);
    let all = SvgExportOptions::new().with_padding(0.0);
    let selected = all.clone().with_scope(SvgExportScope::Selection);
    let full = export_svg(&store, &view, &all);
    assert!(full.contains(&format!("data-summary=\"{summary}\"")));
    assert!(full.contains(&format!("data-trunk=\"{parent}\"")));
    assert!(full.contains(&format!("data-structural=\"{far}\"")));

    view.selection_mut()
        .select_structural_branch(near, SelectionMode::Replace);
    let svg = export_svg(&store, &view, &selected);
    assert!(svg.contains(&format!("data-structural=\"{near}\"")));
    assert!(svg.contains(&format!("data-trunk=\"{parent}\"")));
    assert!(!svg.contains(&format!("data-structural=\"{far}\"")));
    assert!(!svg.contains("data-summary=") && !svg.contains("data-node="));
    assert!(root_bounds(&svg).bottom() < 300.0);

    view.selection_mut()
        .select_node(summary, SelectionMode::Replace);
    let svg = export_svg(&store, &view, &selected);
    assert!(svg.contains(&format!("data-summary=\"{summary}\"")));
    assert!(!svg.contains("data-trunk=") && !svg.contains("data-structural="));
    assert!(root_bounds(&svg).bottom() > 800.0);

    view.set_view_collapsed(&store, parent, Some(true));
    let svg = export_svg(&store, &view, &all);
    assert!(!svg.contains("data-summary=") && !svg.contains("data-trunk="));
    assert!(!svg.contains("data-structural="));
}

#[test]
fn canonical_marker_geometry_is_camera_independent_for_every_kind() {
    use EdgeMarkerKind::*;
    let (mut store, mut view, _, edge) = fixture();
    for (kind, name) in [
        (Arrow, "arrow"),
        (ArrowClosed, "arrow-closed"),
        (Circle, "circle"),
        (CircleOpen, "circle-open"),
        (Diamond, "diamond"),
        (DiamondOpen, "diamond-open"),
        (CrowFoot, "crow-foot"),
        (Bar, "bar"),
    ] {
        let mut graph = store.graph().clone();
        let row = graph.edges.get_mut(&edge).unwrap();
        row.source_marker = kind;
        row.target_marker = kind;
        store.replace_graph(graph).unwrap();
        view.sync_graph(&store);
        let options = SvgExportOptions::new().with_background(Some("ivory".into()));
        let style = |_: &EdgePaintItem| {
            SvgEdgeStyle::new()
                .with_stroke_width(12.)
                .with_dash_pattern([4., 2.])
        };
        let callbacks = SvgExportCallbacks::new().with_edge_style(&style);
        view.set_viewport(ViewportTransform::default());
        let svg = export_svg_with(&store, &view, &options, &callbacks);
        view.set_viewport(ViewportTransform::new(point(-77., 190.), 4.).unwrap());
        assert_eq!(svg, export_svg_with(&store, &view, &options, &callbacks));
        let i = resolve_edge_stroke_interval_with_cap(
            400.,
            0.,
            0.,
            1.,
            1.,
            kind,
            kind,
            12.,
            12.,
            StrokeCap::Round,
            0.,
        )
        .unwrap();
        let element = edge_element(&svg, edge);
        assert_eq!(
            attribute(element, "d"),
            format!(
                "M{} 130L{} 130",
                100. + i.shaft.start as f32,
                100. + i.shaft.end as f32
            )
        );
        assert_eq!(
            attribute(element, "stroke-dashoffset")
                .parse::<f32>()
                .unwrap(),
            i.shaft.start as f32
        );
        for side in ["start", "end"] {
            let (_, tail) = svg
                .split_once(&format!("data-marker-{side}=\"{name}\""))
                .unwrap();
            assert_eq!(
                attribute(tail, "stroke-width").parse::<f32>().unwrap(),
                resolve_marker_stroke_width(kind, i.source_metrics, 12.)
            );
            assert_eq!(
                attribute(tail, "fill") == "ivory",
                matches!(kind, CircleOpen | DiamondOpen)
            );
        }
    }
}
