//! Deterministic, renderer-independent SVG snapshots of a document and its resting view.

#![forbid(unsafe_code)]

use std::fmt::Write;

use crate::geometry::include_canvas_rect;
use crate::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, EdgeMarkerKind, GraphSource,
    InteractionPresentation, NodeFacts, NodeId, PathCommand,
};

/// Styles and layer switches for a world-space SVG snapshot. Invalid numeric options use defaults.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SvgExportOptions {
    pub padding: f32,
    pub background: Option<String>,
    pub include_edges: bool,
    pub include_labels: bool,
    pub include_hulls: bool,
    pub stroke_color: String,
    pub card_fill: String,
    pub card_stroke: String,
    pub container_fill: String,
    pub container_stroke: String,
    pub text_color: String,
    pub font_family: String,
    pub font_size: f32,
}

impl Default for SvgExportOptions {
    fn default() -> Self {
        Self {
            padding: 24.0,
            background: None,
            include_edges: true,
            include_labels: true,
            include_hulls: true,
            stroke_color: "#64748b".into(),
            card_fill: "#ffffff".into(),
            card_stroke: "#cbd5e1".into(),
            container_fill: "#f1f5f9".into(),
            container_stroke: "#94a3b8".into(),
            text_color: "#0f172a".into(),
            font_family: "sans-serif".into(),
            font_size: 14.0,
        }
    }
}

impl SvgExportOptions {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn with_padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    #[must_use]
    pub fn with_background(mut self, background: Option<String>) -> Self {
        self.background = background;
        self
    }

    #[must_use]
    pub const fn with_edges(mut self, include: bool) -> Self {
        self.include_edges = include;
        self
    }

    #[must_use]
    pub const fn with_labels(mut self, include: bool) -> Self {
        self.include_labels = include;
        self
    }

    #[must_use]
    pub const fn with_hulls(mut self, include: bool) -> Self {
        self.include_hulls = include;
        self
    }

    #[must_use]
    pub fn with_stroke_color(mut self, color: impl Into<String>) -> Self {
        self.stroke_color = color.into();
        self
    }

    #[must_use]
    pub fn with_card_fill(mut self, color: impl Into<String>) -> Self {
        self.card_fill = color.into();
        self
    }

    #[must_use]
    pub fn with_card_stroke(mut self, color: impl Into<String>) -> Self {
        self.card_stroke = color.into();
        self
    }

    #[must_use]
    pub fn with_container_fill(mut self, color: impl Into<String>) -> Self {
        self.container_fill = color.into();
        self
    }

    #[must_use]
    pub fn with_container_stroke(mut self, color: impl Into<String>) -> Self {
        self.container_stroke = color.into();
        self
    }

    #[must_use]
    pub fn with_text_color(mut self, color: impl Into<String>) -> Self {
        self.text_color = color.into();
        self
    }

    #[must_use]
    pub fn with_font_family(mut self, family: impl Into<String>) -> Self {
        self.font_family = family.into();
        self
    }

    #[must_use]
    pub const fn with_font_size(mut self, size: f32) -> Self {
        self.font_size = size;
        self
    }
}

/// Exports all effectively visible nodes, using their kind as the default node label.
/// The supplied view is never mutated; viewport zoom and pan do not affect the world-space output.
#[must_use]
pub fn export_svg<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    options: &SvgExportOptions,
) -> String {
    export_svg_with_callbacks(source, view, options, |_, node| node.kind.to_string(), None)
}

/// Exports custom labels and optional node bodies. Custom fragments are trusted raw SVG;
/// the exporter XML-escapes all labels and style attributes, but does not sanitize those fragments.
#[must_use]
#[allow(clippy::type_complexity)]
pub fn export_svg_with_callbacks<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    options: &SvgExportOptions,
    node_label: impl Fn(NodeId, &NodeFacts<'_>) -> String,
    custom_node_svg: Option<&dyn Fn(NodeId, CanvasRect, &NodeFacts<'_>) -> Option<String>>,
) -> String {
    let mut view = view.clone();
    view.sync_graph(source);
    let font_size = if options.font_size.is_finite() && options.font_size > 0.0 {
        options.font_size
    } else {
        SvgExportOptions::default().font_size
    };
    let padding = if options.padding.is_finite() && options.padding >= 0.0 {
        options.padding
    } else {
        SvgExportOptions::default().padding
    };
    let mut bounds = view.content_bounds(source, false);
    let mut containers = String::new();
    let mut cards = String::new();
    let mut labels = String::new();
    for &id in &view.draw_order {
        if !view.is_node_effectively_visible(id) {
            continue;
        }
        let Some(node) = source.node(id) else {
            continue;
        };
        let Some(rect) = view
            .node_rect(source, id)
            .filter(|rect| rect.is_positive_finite())
        else {
            continue;
        };
        let output = if node.is_container {
            &mut containers
        } else {
            &mut cards
        };
        let (fill, stroke) = if node.is_container {
            (&options.container_fill, &options.container_stroke)
        } else {
            (&options.card_fill, &options.card_stroke)
        };
        let hull = view.container_hull(id).filter(|_| options.include_hulls);
        writeln!(output, "<g data-node=\"{id}\">").unwrap();
        if let Some(custom) = custom_node_svg.and_then(|callback| callback(id, rect, &node)) {
            output.push_str(&custom);
            output.push('\n');
        } else if let Some(hull) = hull {
            include_canvas_rect(&mut bounds, hull.bounds());
            writeln!(
                output,
                "<path data-hull=\"{id}\" d=\"{}Z\" fill=\"{}\" stroke=\"{}\"/>",
                path_data(hull.path()),
                xml(fill),
                xml(stroke)
            )
            .unwrap();
        } else {
            rect_element(
                output,
                rect,
                fill,
                Some(stroke),
                if node.is_container { 10 } else { 8 },
            );
        }
        output.push_str("</g>\n");
        if options.include_labels {
            let label = node_label(id, &node);
            let center = if let Some(hull) = hull {
                let anchor = hull.top_right_anchor();
                CanvasPoint::new(
                    anchor.x - text_width(&label, font_size) * 0.5 - 4.0,
                    anchor.y + font_size * 0.6,
                )
            } else if node.is_container && !view.is_container_collapsed(id) {
                CanvasPoint::new(rect.left() + rect.size.width * 0.5, rect.top() + 20.0)
            } else {
                rect.center().unwrap()
            };
            text_element(
                &mut labels,
                &mut bounds,
                center,
                &label,
                font_size,
                options,
                false,
            );
        }
    }
    let mut edges = String::new();
    if options.include_edges {
        let mut ids = Vec::new();
        source.for_each_edge(&mut |edge| ids.push((edge.z_index.unwrap_or_default(), edge.id)));
        ids.sort_unstable();
        let ids: Vec<_> = ids.into_iter().map(|(_, id)| id).collect();
        let plan =
            view.build_edge_paint_plan_for_edges(source, &InteractionPresentation::default(), &ids);
        for trunk in plan.fork_trunks {
            let commands = [
                PathCommand::MoveTo(trunk.start),
                PathCommand::LineTo(trunk.end),
            ];
            path_element(
                &mut edges,
                &commands,
                "data-trunk",
                &trunk.parent.to_string(),
                options,
                EdgeMarkerKind::None,
                EdgeMarkerKind::None,
            );
            include_path_bounds(&mut bounds, &commands);
        }
        for bracket in plan.summary_brackets {
            path_element(
                &mut edges,
                &bracket.path.commands,
                "data-summary",
                &bracket.summary_node.to_string(),
                options,
                EdgeMarkerKind::None,
                EdgeMarkerKind::None,
            );
            include_path_bounds(&mut bounds, &bracket.path.commands);
        }
        for edge in plan.resting_edges.iter().chain(&plan.elevated_edges) {
            let Some(path) = edge.path.path(&view) else {
                continue;
            };
            let (attribute, id) = match edge.view_edge {
                crate::ViewEdgeId::Authored(id) => ("data-edge", id.to_string()),
                crate::ViewEdgeId::Structural(id) => ("data-structural", id.to_string()),
            };
            path_element(
                &mut edges,
                &path.commands,
                attribute,
                &id,
                options,
                edge.source_marker,
                edge.target_marker,
            );
            include_path_bounds(&mut bounds, &path.commands);
            if options.include_labels
                && let Some(id) = edge.authored_edge()
                && let Some(facts) = source.edge(id)
                && let Some(route) = view.edge_route(id)
            {
                if let Some(label) = &facts.label
                    && let Some(anchor) = route.label_anchors.first()
                {
                    text_element(
                        &mut labels,
                        &mut bounds,
                        anchor.point,
                        label,
                        font_size,
                        options,
                        true,
                    );
                }
                for (slot, label) in facts.extra_labels.iter().enumerate() {
                    if let Some(anchor) = route.label_anchors.get(slot + 1) {
                        text_element(
                            &mut labels,
                            &mut bounds,
                            anchor.point,
                            &label.text,
                            font_size,
                            options,
                            true,
                        );
                    }
                }
            }
        }
    }
    let bounds = bounds
        .filter(|rect| rect.is_positive_finite())
        .unwrap_or(CanvasRect::new(
            CanvasPoint::default(),
            CanvasSize::new(1.0, 1.0),
        ));
    let bounds = bounds.expand(padding).unwrap_or(bounds);
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\">\n",
        bounds.left(),
        bounds.top(),
        bounds.size.width,
        bounds.size.height
    );
    if options.include_edges {
        marker_definitions(&mut svg, &options.stroke_color);
    }
    if let Some(background) = &options.background {
        rect_element(&mut svg, bounds, background, None, 0);
    }
    svg.push_str(&containers);
    svg.push_str(&edges);
    svg.push_str(&cards);
    svg.push_str(&labels);
    svg.push_str("</svg>\n");
    svg
}

fn xml(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\t' | '\r' | '\n' => escaped.push(character),
            character if character < ' ' || character == '\u{fffe}' || character == '\u{ffff}' => {
                escaped.push('\u{fffd}')
            }
            character => escaped.push(character),
        }
    }
    escaped
}

fn path_data(commands: &[PathCommand]) -> String {
    let mut data = String::new();
    for command in commands {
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
    data
}

fn include_path_bounds(bounds: &mut Option<CanvasRect>, commands: &[PathCommand]) {
    let path = crate::EdgePath {
        commands: commands.to_vec(),
        label: crate::EdgePathLabel {
            point: CanvasPoint::default(),
            offset_x: 0.0,
            offset_y: 0.0,
        },
    };
    if let Some(rect) = path
        .conservative_bounds()
        .and_then(|rect| rect.expand(10.0))
    {
        include_canvas_rect(bounds, rect);
    }
}

fn rect_element(
    output: &mut String,
    rect: CanvasRect,
    fill: &str,
    stroke: Option<&str>,
    radius: u8,
) {
    write!(
        output,
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{radius}\" fill=\"{}\"",
        rect.left(),
        rect.top(),
        rect.size.width,
        rect.size.height,
        xml(fill)
    )
    .unwrap();
    if let Some(stroke) = stroke {
        write!(output, " stroke=\"{}\"", xml(stroke)).unwrap();
    }
    output.push_str("/>\n");
}

fn text_width(text: &str, font_size: f32) -> f32 {
    text.lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0) as f32
        * font_size
        * 0.65
}

fn text_element(
    output: &mut String,
    bounds: &mut Option<CanvasRect>,
    center: CanvasPoint,
    text: &str,
    font_size: f32,
    options: &SvgExportOptions,
    knockout: bool,
) {
    if text.is_empty() || !center.is_finite() {
        return;
    }
    let lines: Vec<_> = text.lines().collect();
    let line_height = font_size * 1.2;
    let height = line_height * lines.len() as f32;
    let width = text_width(text, font_size);
    let rect = CanvasRect::new(
        CanvasPoint::new(center.x - width * 0.5, center.y - height * 0.5),
        CanvasSize::new(width, height),
    );
    if !rect.is_positive_finite() {
        return;
    }
    include_canvas_rect(bounds, rect);
    if knockout && let Some(padded) = rect.expand(3.0) {
        rect_element(output, padded, &options.card_fill, None, 3);
        include_canvas_rect(bounds, padded);
    }
    write!(output, "<text text-anchor=\"middle\" dominant-baseline=\"central\" fill=\"{}\" font-family=\"{}\" font-size=\"{font_size}\">",
        xml(&options.text_color), xml(&options.font_family)).unwrap();
    for (index, line) in lines.iter().enumerate() {
        let baseline = center.y + (index as f32 - (lines.len() as f32 - 1.0) * 0.5) * line_height;
        write!(
            output,
            "<tspan x=\"{}\" y=\"{baseline}\">{}</tspan>",
            center.x,
            xml(line)
        )
        .unwrap();
    }
    output.push_str("</text>\n");
}

#[allow(clippy::too_many_arguments)]
fn path_element(
    output: &mut String,
    commands: &[PathCommand],
    attribute: &str,
    id: &str,
    options: &SvgExportOptions,
    source: EdgeMarkerKind,
    target: EdgeMarkerKind,
) {
    write!(output, "<path {attribute}=\"{id}\" d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"",
        path_data(commands), xml(&options.stroke_color)).unwrap();
    for (endpoint, marker) in [("start", source), ("end", target)] {
        if let Some(name) = marker_name(marker) {
            write!(output, " marker-{endpoint}=\"url(#jf-{name})\"").unwrap();
        }
    }
    output.push_str("/>\n");
}

fn marker_name(marker: EdgeMarkerKind) -> Option<&'static str> {
    match marker {
        EdgeMarkerKind::None => None,
        EdgeMarkerKind::Arrow => Some("arrow"),
        EdgeMarkerKind::ArrowClosed => Some("arrow-closed"),
        EdgeMarkerKind::Circle => Some("circle"),
        EdgeMarkerKind::CircleOpen => Some("circle-open"),
        EdgeMarkerKind::Diamond => Some("diamond"),
        EdgeMarkerKind::DiamondOpen => Some("diamond-open"),
        EdgeMarkerKind::Bar => Some("bar"),
    }
}

fn marker_definitions(output: &mut String, color: &str) {
    output.push_str("<defs>\n");
    for (name, shape, filled) in [
        ("arrow", "<path d=\"M-7 -4L0 0L-7 4\"/>", false),
        ("arrow-closed", "<path d=\"M-7 -4L0 0L-7 4Z\"/>", true),
        ("circle", "<circle cx=\"-3\" r=\"3\"/>", true),
        ("circle-open", "<circle cx=\"-3\" r=\"3\"/>", false),
        ("diamond", "<path d=\"M0 0L-4 -3L-8 0L-4 3Z\"/>", true),
        ("diamond-open", "<path d=\"M0 0L-4 -3L-8 0L-4 3Z\"/>", false),
        ("bar", "<path d=\"M0 -4L0 4\"/>", false),
    ] {
        let color = xml(color);
        writeln!(output, "<marker id=\"jf-{name}\" viewBox=\"-9 -5 10 10\" refX=\"0\" refY=\"0\" markerWidth=\"10\" markerHeight=\"10\" orient=\"auto-start-reverse\" markerUnits=\"strokeWidth\"><g stroke=\"{color}\" fill=\"{}\">{shape}</g></marker>",
            if filled { &color } else { "none" }).unwrap();
    }
    output.push_str("</defs>\n");
}
