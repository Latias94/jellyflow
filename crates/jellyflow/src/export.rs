//! Deterministic, renderer-independent SVG snapshots of a document and its resting view.

#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::fmt::Write;

use crate::geometry::include_canvas_rect;
use crate::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, EdgeFlattenOptions, EdgeId,
    EdgeLabelCandidate, EdgeMarkerKind, EdgePaintItem, EdgePath, GraphSource,
    HierarchicalSpatialIndex, InteractionPresentation, NodeFacts, NodeId, PathCommand, StrokeCap,
    TrunkStyleAccumulator, ViewEdgeId, ViewPoint, ViewRect, ViewSize, ViewportTransform,
    flatten_edge_path, knockout_polyline_spans, resolve_edge_label_rects,
};

/// The effectively visible document content to export.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub enum SvgExportScope {
    #[default]
    AllVisible,
    /// Selected nodes, selected connectors, and connectors between selected visible endpoints.
    /// Selecting an edge alone does not implicitly select its endpoint cards.
    Selection,
    /// World-space crop. Content is clipped to this rectangle, excluding export padding.
    CanvasRect(CanvasRect),
    /// The screen rectangle at `(0, 0)` with this size, unprojected through the view's camera.
    Viewport(ViewSize),
}

impl SvgExportScope {
    #[must_use]
    pub const fn rect(rect: CanvasRect) -> Self {
        Self::CanvasRect(rect)
    }

    #[must_use]
    pub const fn viewport(size: ViewSize) -> Self {
        Self::Viewport(size)
    }
}

/// A trusted replacement for a node body. The default node label is suppressed unless requested.
/// Fragments use world coordinates; report any overflow beyond the card through `with_bounds`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SvgNodeOverride {
    pub svg: String,
    pub draw_default_label: bool,
    pub bounds: Option<CanvasRect>,
}

impl SvgNodeOverride {
    #[must_use]
    pub fn new(svg: impl Into<String>) -> Self {
        Self::replace(svg)
    }

    #[must_use]
    pub fn replace(svg: impl Into<String>) -> Self {
        Self {
            svg: svg.into(),
            draw_default_label: false,
            bounds: None,
        }
    }

    #[must_use]
    pub fn with_default_label(svg: impl Into<String>) -> Self {
        Self::replace(svg).with_label(true)
    }

    #[must_use]
    pub const fn with_label(mut self, include: bool) -> Self {
        self.draw_default_label = include;
        self
    }

    #[must_use]
    pub const fn with_bounds(mut self, bounds: CanvasRect) -> Self {
        self.bounds = Some(bounds);
        self
    }
}

impl From<String> for SvgNodeOverride {
    fn from(svg: String) -> Self {
        Self::replace(svg)
    }
}

impl From<&str> for SvgNodeOverride {
    fn from(svg: &str) -> Self {
        Self::replace(svg)
    }
}

/// Optional overrides for a world-space stroke. An unset color inherits the export stroke color.
/// Unset or invalid widths use 1.5. Unset or non-finite opacity uses 1.
/// Widths are capped at the core's `MAX_STROKE_WIDTH_PX`.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct SvgEdgeStyle {
    pub stroke_color: Option<String>,
    pub stroke_width: Option<f32>,
    pub end_width: Option<f32>,
    pub cap: Option<StrokeCap>,
    /// An SVG `stroke-dasharray` value, escaped when written to the document.
    pub dash_array: Option<String>,
    pub opacity: Option<f32>,
    pub gradient_end_color: Option<String>,
    dash_offset: f32,
}

impl SvgEdgeStyle {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_stroke_color(mut self, color: impl Into<String>) -> Self {
        self.stroke_color = Some(color.into());
        self
    }

    #[must_use]
    pub fn with_gradient(mut self, source: impl Into<String>, target: impl Into<String>) -> Self {
        self.stroke_color = Some(source.into());
        self.gradient_end_color = Some(target.into());
        self
    }

    #[must_use]
    pub const fn with_taper(mut self, start: f32, end: f32) -> Self {
        self.stroke_width = Some(start);
        self.end_width = Some(end);
        self
    }
    #[must_use]
    pub const fn with_cap(mut self, cap: StrokeCap) -> Self {
        self.cap = Some(cap);
        self
    }
    #[must_use]
    pub const fn with_stroke_width(mut self, width: f32) -> Self {
        self.stroke_width = Some(width);
        self
    }

    #[must_use]
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = Some(opacity);
        self
    }

    #[must_use]
    pub fn with_dash_array(mut self, value: impl Into<String>) -> Self {
        self.dash_array = Some(value.into());
        self
    }

    /// Writes numeric dash lengths as an SVG array. Invalid patterns use a solid stroke.
    #[must_use]
    pub fn with_dash_pattern(mut self, pattern: impl IntoIterator<Item = f32>) -> Self {
        let mut array = String::new();
        let mut has_positive_length = false;
        self.dash_array = None;
        for length in pattern {
            if !length.is_finite() || length < 0.0 {
                return self;
            }
            has_positive_length |= length > 0.0;
            if !array.is_empty() {
                array.push(' ');
            }
            write!(array, "{length}").unwrap();
        }
        self.dash_array = has_positive_length.then_some(array);
        self
    }

    #[must_use]
    pub const fn with_dash_offset(mut self, offset: f32) -> Self {
        self.dash_offset = offset;
        self
    }
}

#[derive(Clone, PartialEq)]
struct ResolvedSvgEdgeStyle<'a> {
    stroke_color: Cow<'a, str>,
    stroke_width: f32,
    end_width: Option<f32>,
    cap: StrokeCap,
    dash_array: Option<String>,
    opacity: f32,
    gradient_end_color: Option<String>,
    dash_offset: f32,
}

impl<'a> ResolvedSvgEdgeStyle<'a> {
    fn new(style: SvgEdgeStyle, fallback_color: &'a str) -> Self {
        Self {
            stroke_color: style
                .stroke_color
                .map_or(Cow::Borrowed(fallback_color), Cow::Owned),
            stroke_width: style
                .stroke_width
                .filter(|width| width.is_finite() && *width > 0.0)
                .unwrap_or(1.5)
                .min(crate::MAX_STROKE_WIDTH_PX),
            cap: style.cap.unwrap_or_default(),
            end_width: style
                .end_width
                .filter(|v| v.is_finite() && *v > 0.)
                .map(|v| v.min(crate::MAX_STROKE_WIDTH_PX)),
            dash_array: style.dash_array.filter(|array| !array.trim().is_empty()),
            opacity: style
                .opacity
                .filter(|opacity| opacity.is_finite())
                .unwrap_or(1.0)
                .clamp(0.0, 1.0),
            gradient_end_color: style.gradient_end_color,
            dash_offset: if style.dash_offset.is_finite() {
                style.dash_offset
            } else {
                0.0
            },
        }
    }
}

/// Borrowed host drawing callbacks. Pass trusted world-space SVG markup to the fragment callbacks.
/// `node_override` takes precedence over the String-returning `custom_node_svg` callback.
/// Layer callbacks receive the final padded SVG bounds and run exactly once, even for an empty crop.
#[derive(Clone, Copy, Default)]
#[non_exhaustive]
#[allow(clippy::type_complexity)]
pub struct SvgExportCallbacks<'a> {
    /// Measures one line in canvas units. Invalid widths use the built-in estimate.
    pub measure_text: Option<&'a SvgTextMeasurer<'a>>,
    pub node_label: Option<&'a dyn Fn(NodeId, &NodeFacts<'_>) -> String>,
    pub custom_node_svg: Option<&'a dyn Fn(NodeId, CanvasRect, &NodeFacts<'_>) -> Option<String>>,
    pub node_override:
        Option<&'a dyn Fn(NodeId, CanvasRect, &NodeFacts<'_>) -> Option<SvgNodeOverride>>,
    /// Called once per selection-eligible connector, including derived structural connectors.
    /// Crops are applied after resolving stroke width, so thick strokes can enter the crop.
    pub edge_style: Option<&'a dyn Fn(&EdgePaintItem) -> SvgEdgeStyle>,
    pub trunk_style: Option<&'a dyn Fn(&crate::EdgeStyleTarget) -> SvgEdgeStyle>,
    pub backdrop_svg: Option<&'a dyn Fn(CanvasRect) -> String>,
    pub foreground_svg: Option<&'a dyn Fn(CanvasRect) -> String>,
}

/// Measures a line of text at the specified font size.
pub type SvgTextMeasurer<'a> = dyn Fn(&str, f32) -> f32 + 'a;

impl<'a> SvgExportCallbacks<'a> {
    #[must_use]
    pub fn with_trunk_style(
        mut self,
        callback: &'a dyn Fn(&crate::EdgeStyleTarget) -> SvgEdgeStyle,
    ) -> Self {
        self.trunk_style = Some(callback);
        self
    }
    #[must_use]
    pub fn with_measure_text(mut self, callback: &'a SvgTextMeasurer<'a>) -> Self {
        self.measure_text = Some(callback);
        self
    }

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_node_label(
        mut self,
        callback: &'a dyn Fn(NodeId, &NodeFacts<'_>) -> String,
    ) -> Self {
        self.node_label = Some(callback);
        self
    }

    #[must_use]
    pub fn with_node_svg(
        mut self,
        callback: &'a dyn Fn(NodeId, CanvasRect, &NodeFacts<'_>) -> Option<String>,
    ) -> Self {
        self.custom_node_svg = Some(callback);
        self
    }

    #[must_use]
    pub fn with_node_override(
        mut self,
        callback: &'a dyn Fn(NodeId, CanvasRect, &NodeFacts<'_>) -> Option<SvgNodeOverride>,
    ) -> Self {
        self.node_override = Some(callback);
        self
    }

    #[must_use]
    pub fn with_edge_style(mut self, callback: &'a dyn Fn(&EdgePaintItem) -> SvgEdgeStyle) -> Self {
        self.edge_style = Some(callback);
        self
    }

    #[must_use]
    pub fn with_backdrop_svg(mut self, callback: &'a dyn Fn(CanvasRect) -> String) -> Self {
        self.backdrop_svg = Some(callback);
        self
    }

    #[must_use]
    pub fn with_foreground_svg(mut self, callback: &'a dyn Fn(CanvasRect) -> String) -> Self {
        self.foreground_svg = Some(callback);
        self
    }
}

/// Base text direction for the exported document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SvgTextDirection {
    Ltr,
    Rtl,
    Auto,
}

/// Styles and layer switches for a world-space SVG snapshot. Invalid numeric options use defaults.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SvgExportOptions {
    pub scope: SvgExportScope,
    pub padding: f32,
    pub background: Option<String>,
    pub include_edges: bool,
    pub include_labels: bool,
    /// Opts custom node bodies into the default label pass.
    pub include_custom_node_labels: bool,
    pub include_hulls: bool,
    pub stroke_color: String,
    pub card_fill: String,
    pub card_stroke: String,
    pub container_fill: String,
    pub container_stroke: String,
    pub text_color: String,
    pub lang: Option<String>,
    pub direction: Option<SvgTextDirection>,
    pub font_family: String,
    pub font_size: f32,
}

impl Default for SvgExportOptions {
    fn default() -> Self {
        Self {
            scope: SvgExportScope::AllVisible,
            padding: 24.0,
            background: None,
            include_edges: true,
            include_labels: true,
            include_custom_node_labels: false,
            include_hulls: true,
            stroke_color: "#64748b".into(),
            card_fill: "#ffffff".into(),
            card_stroke: "#cbd5e1".into(),
            container_fill: "#f1f5f9".into(),
            container_stroke: "#94a3b8".into(),
            text_color: "#0f172a".into(),
            lang: None,
            direction: None,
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
    pub fn dark() -> Self {
        Self {
            background: Some("#0f172a".into()),
            stroke_color: "#94a3b8".into(),
            card_fill: "#1e293b".into(),
            card_stroke: "#475569".into(),
            container_fill: "#172033".into(),
            container_stroke: "#64748b".into(),
            text_color: "#f1f5f9".into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub const fn with_scope(mut self, scope: SvgExportScope) -> Self {
        self.scope = scope;
        self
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
    pub const fn with_custom_node_labels(mut self, include: bool) -> Self {
        self.include_custom_node_labels = include;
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
    pub fn with_lang(mut self, lang: impl Into<String>) -> Self {
        self.lang = Some(lang.into());
        self
    }

    #[must_use]
    pub const fn with_direction(mut self, direction: SvgTextDirection) -> Self {
        self.direction = Some(direction);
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

/// Exports the configured scope, using node kinds as labels and a copy of the supplied view.
/// All SVG geometry is world-space. Camera zoom and pan determine the viewport crop.
#[must_use]
pub fn export_svg<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    options: &SvgExportOptions,
) -> String {
    export_svg_with(source, view, options, &SvgExportCallbacks::default())
}

/// Exports custom labels and optional node bodies while retaining String-returning callbacks.
/// Custom bodies replace the default label unless `with_custom_node_labels(true)` is requested.
/// For per-node label opt-in, stroke styles, or host layers, use `export_svg_with`.
#[must_use]
#[allow(clippy::type_complexity)]
pub fn export_svg_with_callbacks<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    options: &SvgExportOptions,
    node_label: impl Fn(NodeId, &NodeFacts<'_>) -> String,
    custom_node_svg: Option<&dyn Fn(NodeId, CanvasRect, &NodeFacts<'_>) -> Option<String>>,
) -> String {
    let mut callbacks = SvgExportCallbacks::new().with_node_label(&node_label);
    callbacks.custom_node_svg = custom_node_svg;
    export_svg_with(source, view, options, &callbacks)
}

/// Exports a deterministic resting snapshot with host node, stroke, and world-space layer hooks.
/// Labels and style attributes are escaped. Supply trusted SVG for custom fragments.
/// Register host overflow with `CanvasView::set_extra_content_bounds` for all-visible exports.
/// Invalid rectangle and viewport scopes export an empty crop.
#[must_use]
pub fn export_svg_with<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    options: &SvgExportOptions,
    callbacks: &SvgExportCallbacks<'_>,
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
    let scope = ExportScope::new(options.scope, &view);
    // Only the crop uses the live camera. Evaluate port insets and paint at world scale.
    view.set_viewport(ViewportTransform::default());
    let mut scene = SvgScene {
        bounds: if matches!(options.scope, SvgExportScope::AllVisible) {
            view.extra_content_bounds()
        } else {
            None
        },
        ..SvgScene::default()
    };
    let obstacles = paint_nodes(
        source, &view, &scope, options, callbacks, font_size, &mut scene,
    );
    if options.include_edges && !matches!(scope, ExportScope::Empty) {
        paint_edges(
            source, &mut view, &scope, &obstacles, options, callbacks, font_size, &mut scene,
        );
    }
    scene.finish(&scope, options, callbacks, padding)
}

#[derive(Default)]
struct SvgScene {
    bounds: Option<CanvasRect>,
    backdrop: String,
    foreground: String,
    edges: String,
    labels: String,
    definitions: String,
}

fn paint_nodes<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    scope: &ExportScope,
    options: &SvgExportOptions,
    callbacks: &SvgExportCallbacks<'_>,
    font_size: f32,
    scene: &mut SvgScene,
) -> Vec<ViewRect> {
    let mut obstacles = Vec::new();
    for &id in &view.draw_order {
        if !view.is_node_effectively_visible(id) || !scope.includes_node(view, id) {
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
        let (fill, stroke) = if node.is_container {
            (&options.container_fill, &options.container_stroke)
        } else {
            (&options.card_fill, &options.card_stroke)
        };
        let hull = view.container_hull(id).filter(|_| options.include_hulls);
        let custom = callbacks
            .node_override
            .and_then(|callback| callback(id, rect, &node))
            .or_else(|| {
                callbacks
                    .custom_node_svg
                    .and_then(|callback| callback(id, rect, &node))
                    .map(SvgNodeOverride::from)
            });
        let visual_bounds = match &custom {
            Some(custom) => custom
                .bounds
                .filter(|bounds| bounds.is_positive_finite())
                .and_then(|bounds| bounds.union(rect))
                .unwrap_or(rect),
            None => hull.map_or(rect, crate::RoundedHull::bounds),
        };
        let mut visual_bounds = visual_bounds.expand(0.5).unwrap_or(visual_bounds);
        let label = if options.include_labels
            && custom.as_ref().is_none_or(|custom| {
                custom.draw_default_label || options.include_custom_node_labels
            }) {
            let label = callbacks
                .node_label
                .map_or_else(|| node.kind.to_string(), |callback| callback(id, &node));
            let width = text_width(&label, font_size, callbacks.measure_text);
            let center = if let Some(hull) = hull.filter(|_| custom.is_none()) {
                let anchor = hull.top_right_anchor();
                CanvasPoint::new(anchor.x - width * 0.5 - 4.0, anchor.y + font_size * 0.6)
            } else if node.is_container && !view.is_container_collapsed(id) {
                CanvasPoint::new(rect.left() + rect.size.width * 0.5, rect.top() + 20.0)
            } else {
                rect.center().unwrap()
            };
            text_bounds(center, &label, font_size, width).map(|label_bounds| {
                visual_bounds = visual_bounds.union(label_bounds).unwrap_or(visual_bounds);
                (label, center)
            })
        } else {
            None
        };
        if !node.is_container || view.is_container_collapsed(id) {
            obstacles.extend(rect.to_view_rect(ViewportTransform::default()));
        }
        if !scope.intersects(visual_bounds) {
            continue;
        }
        include_canvas_rect(&mut scene.bounds, visual_bounds);
        let output = if node.z_index < 0 {
            &mut scene.backdrop
        } else {
            &mut scene.foreground
        };
        writeln!(output, "<g data-node=\"{id}\">").unwrap();
        if let Some(custom) = &custom {
            output.push_str(&custom.svg);
            output.push('\n');
        } else if let Some(hull) = hull {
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
        if let Some((label, center)) = label {
            text_element(output, center, &label, font_size, options);
        }
        output.push_str("</g>\n");
    }
    obstacles
}

#[allow(clippy::too_many_arguments)]
fn paint_edges<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    scope: &ExportScope,
    obstacles: &[ViewRect],
    options: &SvgExportOptions,
    callbacks: &SvgExportCallbacks<'_>,
    font_size: f32,
    scene: &mut SvgScene,
) {
    let mut ids = Vec::new();
    source.for_each_edge(&mut |edge| {
        if !matches!(scope, ExportScope::Selection)
            || view.selection().edges.contains(&edge.id)
            || view
                .visible_endpoint_or_proxy(edge.source)
                .zip(view.visible_endpoint_or_proxy(edge.target))
                .is_some_and(|(source, target)| scope.includes_node_pair(view, source, target))
        {
            ids.push((edge.z_index.unwrap_or_default(), edge.id));
        }
    });
    ids.sort_unstable();
    let ids: Vec<_> = ids.into_iter().map(|(_, id)| id).collect();
    let plan =
        view.build_edge_paint_plan_for_edges(source, &InteractionPresentation::default(), &ids);
    let items: Vec<_> = plan
        .resting_edges
        .iter()
        .chain(&plan.elevated_edges)
        .filter(|item| scope.includes_edge(view, item))
        .collect();
    let knockouts = edge_labels(
        source,
        view,
        &items,
        scope,
        obstacles,
        options,
        font_size,
        callbacks.measure_text,
        &mut scene.labels,
        &mut scene.bounds,
    );
    let fallback_color = options.stroke_color.as_str();
    let default_style = ResolvedSvgEdgeStyle::new(SvgEdgeStyle::default(), fallback_color);
    let styles = callbacks.edge_style.map(|style| {
        items
            .iter()
            .map(|item| ResolvedSvgEdgeStyle::new(style(item), fallback_color))
            .collect::<Vec<_>>()
    });
    let style_at = |slot: usize| {
        styles
            .as_ref()
            .map_or(&default_style, |styles| &styles[slot])
    };
    let mut groups = TrunkStyleAccumulator::new();
    // Preserve CSS dash spelling separately from color consensus on rainbow branches.
    let mut patterns = rustc_hash::FxHashMap::default();
    let resting_count = plan
        .resting_edges
        .iter()
        .filter(|e| scope.includes_edge(view, e))
        .count();
    for (slot, item) in items.iter().enumerate() {
        let st = style_at(slot);
        let mut base = crate::EdgeStyle::new()
            .with_taper(st.stroke_width, st.end_width.unwrap_or(st.stroke_width));
        base.cap = Some(st.cap);
        base.opacity = Some(st.opacity);
        if let Some(key) = item.trunk_group {
            let dash = (st.dash_array.as_deref(), st.dash_offset);
            patterns
                .entry(key)
                .and_modify(|g| {
                    if *g != dash {
                        *g = (None, 0.);
                    }
                })
                .or_insert(dash);
        }
        groups.record_edge_item(item, base, st.stroke_color.as_ref(), st.stroke_width);
    }
    let filtered;
    let trunks = if matches!(scope, ExportScope::Selection) {
        filtered = plan.filtered_trunks(source, view, &items);
        &filtered
    } else {
        &plan
    };
    let paint_leg =
        |scene: &mut SvgScene, slot: usize, joint: Option<(f32, f32)>, grouped: bool| {
            let edge = items[slot];
            let Some(path) = plan.path(edge, view) else {
                return;
            };
            let (attribute, id, key) = match edge.view_edge {
                ViewEdgeId::Authored(id) => ("data-edge", id.to_string(), format!("edge-{id}")),
                ViewEdgeId::Structural(id) => (
                    "data-structural",
                    id.to_string(),
                    format!("structural-{id}"),
                ),
            };
            let flattened = plan.paint_segments(edge, view);
            let mut leg = style_at(slot).clone();
            if let Some((w, _)) = joint {
                leg.end_width.get_or_insert(leg.stroke_width);
                leg.stroke_width = w;
            }
            if grouped {
                leg.opacity = 1.;
            }
            paint_path(
                scene,
                &path.to_owned(),
                flattened,
                scope,
                &knockouts,
                &leg,
                options,
                SvgPathTag {
                    markers: [edge.source_marker, edge.target_marker],
                    source_backoff: joint.map_or(
                        if edge.source_marker == EdgeMarkerKind::None {
                            0.
                        } else {
                            edge.source_marker_backoff_px
                        },
                        |(_, carry)| carry,
                    ),
                    target_backoff: edge.target_marker_backoff_px,
                    ..SvgPathTag::new(attribute, &id, &key)
                },
            );
        };
    let mut grouped = 0;
    let mut joints = rustc_hash::FxHashMap::default();
    for (slot, t) in trunks.shared_trunks.iter().enumerate() {
        let base = groups.base(t.group);
        let color = base.color.unwrap_or(fallback_color);
        let (dash, phase) = patterns[&t.group];
        let mut custom = callbacks
            .trunk_style
            .map(|f| f(&crate::EdgeStyleTarget::from_trunk(t)))
            .unwrap_or_default();
        custom.stroke_width = custom.stroke_width.or(base.width);
        custom.end_width = custom.end_width.or(base.end_width);
        custom.opacity = custom.opacity.or(base.opacity);
        custom.cap = custom.cap.or(base.cap);
        if custom.dash_array.is_none() {
            custom.dash_array = dash.map(str::to_owned);
            custom.dash_offset = phase;
        }
        let mut style = ResolvedSvgEdgeStyle::new(custom, color);
        let w = style.stroke_width;
        let joint = w + (style.end_width.unwrap_or(w) - w) * t.stem_taper_ratio;
        let (source_backoff, carry) = t.split_backoff(
            1.,
            t.source_marker,
            1.,
            if t.source_marker == EdgeMarkerKind::None {
                0.
            } else {
                t.source_marker_backoff_px
            },
        );
        joints.insert(t.group, (joint, carry));
        style.end_width = Some(joint);
        let opacity = style.opacity;
        if opacity == 0. {
            continue;
        }
        style.opacity = 1.;
        let before = scene.edges.len();
        if opacity < 1. {
            writeln!(scene.edges, r#"<g opacity="{opacity}">"#).unwrap();
        }
        let content = scene.edges.len();
        for (arm, cmd) in trunks
            .trunk_commands(t)
            .unwrap()
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
        {
            let id = t.group.parent.to_string();
            let key = format!("trunk-{slot}-{arm}");
            let mut tag = SvgPathTag::new("data-trunk", &id, &key);
            if arm == 0 {
                tag.markers[0] = t.source_marker;
                tag.source_backoff = source_backoff;
            }
            paint_path(
                scene,
                &export_path(cmd.to_vec()),
                None,
                scope,
                &knockouts,
                &style,
                options,
                tag,
            );
        }
        if opacity < 1. {
            // A composite may consume only the contiguous resting prefix directly
            // adjacent to this trunk. Other trunks and brackets are barriers too.
            if style.gradient_end_color.is_none()
                && slot + 1 == trunks.shared_trunks.len()
                && plan.summary_brackets.is_empty()
            {
                for (i, item) in items.iter().take(resting_count).enumerate() {
                    let leg = style_at(i);
                    if item.trunk_group != Some(t.group)
                        || leg.opacity != opacity
                        || leg.stroke_color != style.stroke_color
                        || leg.gradient_end_color.is_some()
                    {
                        break;
                    }
                    paint_leg(scene, i, Some((joint, carry)), true);
                    grouped += 1;
                }
            }
            if scene.edges.len() == content {
                scene.edges.truncate(before);
            } else {
                scene.edges.push_str("</g>\n");
            }
        }
    }
    for bracket in &plan.summary_brackets {
        if !scope.includes_node(view, bracket.summary_node) {
            continue;
        }
        let id = bracket.summary_node.to_string();
        let key = format!("summary-{id}");
        paint_path(
            scene,
            &plan
                .bracket_path(bracket)
                .expect("current bracket")
                .to_owned(),
            None,
            scope,
            &knockouts,
            &default_style,
            options,
            SvgPathTag::new("data-summary", &id, &key),
        );
    }
    for (slot, edge) in items.iter().enumerate() {
        if slot >= grouped {
            paint_leg(
                scene,
                slot,
                edge.trunk_group.and_then(|g| joints.get(&g).copied()),
                false,
            );
        }
    }
}

impl SvgScene {
    fn finish(
        self,
        scope: &ExportScope,
        options: &SvgExportOptions,
        callbacks: &SvgExportCallbacks<'_>,
        padding: f32,
    ) -> String {
        let bounds = scope
            .clip()
            .or(self.bounds)
            .filter(|rect| rect.is_positive_finite())
            .unwrap_or_else(empty_bounds);
        let bounds = bounds.expand(padding).unwrap_or(bounds);
        let mut attributes = String::new();
        if let Some(lang) = &options.lang {
            write!(attributes, " lang=\"{}\"", xml(lang)).unwrap();
        }
        if let Some(direction) = options.direction {
            let direction = match direction {
                SvgTextDirection::Ltr => "ltr",
                SvgTextDirection::Rtl => "rtl",
                SvgTextDirection::Auto => "auto",
            };
            write!(attributes, " direction=\"{direction}\"").unwrap();
        }
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\"{attributes}>\n",
            bounds.left(),
            bounds.top(),
            bounds.size.width,
            bounds.size.height
        );
        if !self.definitions.is_empty() {
            svg.push_str("<defs>\n");
            svg.push_str(&self.definitions);
            svg.push_str("</defs>\n");
        }
        if let Some(background) = &options.background {
            rect_element(&mut svg, bounds, background, None, 0);
        }
        if let Some(clip) = scope.clip() {
            svg.push_str(
                "<defs><clipPath id=\"jf-export-clip\" clipPathUnits=\"userSpaceOnUse\">\n",
            );
            rect_element(&mut svg, clip, "#ffffff", None, 0);
            svg.push_str("</clipPath></defs>\n<g clip-path=\"url(#jf-export-clip)\">\n");
        } else if matches!(scope, ExportScope::Empty) {
            svg.push_str("<g display=\"none\">\n");
        }
        if let Some(callback) = callbacks.backdrop_svg {
            layer_element(&mut svg, "backdrop", &callback(bounds));
        }
        layer_element(&mut svg, "backdrop-nodes", &self.backdrop);
        layer_element(&mut svg, "edges", &self.edges);
        layer_element(&mut svg, "foreground-nodes", &self.foreground);
        layer_element(&mut svg, "edge-labels", &self.labels);
        if let Some(callback) = callbacks.foreground_svg {
            layer_element(&mut svg, "foreground", &callback(bounds));
        }
        if matches!(scope, ExportScope::Clip(_) | ExportScope::Empty) {
            svg.push_str("</g>\n");
        }
        svg.push_str("</svg>\n");
        svg
    }
}

enum ExportScope {
    AllVisible,
    Selection,
    Clip(CanvasRect),
    Empty,
}

impl ExportScope {
    fn new(scope: SvgExportScope, view: &CanvasView) -> Self {
        match scope {
            SvgExportScope::AllVisible => Self::AllVisible,
            SvgExportScope::Selection => Self::Selection,
            SvgExportScope::CanvasRect(rect) if rect.is_positive_finite() => Self::Clip(rect),
            SvgExportScope::CanvasRect(_) => Self::Empty,
            SvgExportScope::Viewport(size) => ViewRect::new(ViewPoint::default(), size)
                .to_canvas_rect(view.viewport())
                .map_or(Self::Empty, Self::Clip),
        }
    }

    fn clip(&self) -> Option<CanvasRect> {
        match self {
            Self::Clip(rect) => Some(*rect),
            _ => None,
        }
    }

    fn includes_node(&self, view: &CanvasView, id: NodeId) -> bool {
        match self {
            Self::AllVisible | Self::Clip(_) => true,
            Self::Selection => view.selection().nodes.contains(&id),
            Self::Empty => false,
        }
    }

    fn includes_edge(&self, view: &CanvasView, edge: &EdgePaintItem) -> bool {
        match self {
            Self::AllVisible | Self::Clip(_) => return true,
            Self::Empty => return false,
            Self::Selection => {}
        }
        let selection = view.selection();
        let selected = match edge.view_edge {
            ViewEdgeId::Authored(id) => selection.edges.contains(&id),
            ViewEdgeId::Structural(child) => selection.structural_branches.contains(&child),
        };
        selected || self.includes_node_pair(view, edge.effective_source, edge.effective_target)
    }

    fn includes_node_pair(&self, view: &CanvasView, source: NodeId, target: NodeId) -> bool {
        self.includes_node(view, source) && self.includes_node(view, target)
    }

    fn intersects(&self, rect: CanvasRect) -> bool {
        match self {
            Self::Clip(clip) => clip.intersects(rect),
            Self::Empty => false,
            _ => true,
        }
    }
}

fn empty_bounds() -> CanvasRect {
    CanvasRect::new(CanvasPoint::default(), CanvasSize::new(1.0, 1.0))
}

fn layer_element(output: &mut String, name: &str, svg: &str) {
    writeln!(output, "<g data-layer=\"{name}\">").unwrap();
    output.push_str(svg);
    output.push_str("\n</g>\n");
}

struct ExportLabel {
    edge: EdgeId,
    slot: usize,
    text: String,
    candidate: EdgeLabelCandidate,
}

#[derive(Default)]
struct LabelKnockouts {
    rects: Vec<CanvasRect>,
    index: HierarchicalSpatialIndex<usize>,
}

impl LabelKnockouts {
    fn push(&mut self, rect: CanvasRect) {
        self.index.upsert(self.rects.len(), rect);
        self.rects.push(rect);
    }

    fn overlapping(&self, bounds: CanvasRect) -> Vec<CanvasRect> {
        let mut candidates = self.index.query_rect(bounds.expand(1.0).unwrap_or(bounds));
        candidates.sort_unstable();
        candidates
            .into_iter()
            .filter_map(|slot| self.rects[slot].expand(1.0))
            .filter(|rect| rect.intersects(bounds))
            .collect()
    }
}

#[allow(clippy::too_many_arguments)]
fn edge_labels<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    items: &[&EdgePaintItem],
    scope: &ExportScope,
    obstacles: &[ViewRect],
    options: &SvgExportOptions,
    font_size: f32,
    measure: Option<&SvgTextMeasurer<'_>>,
    output: &mut String,
    bounds: &mut Option<CanvasRect>,
) -> LabelKnockouts {
    if !options.include_labels {
        return LabelKnockouts::default();
    }
    let mut labels = Vec::new();
    for item in items {
        let Some(id) = item.authored_edge() else {
            continue;
        };
        let Some(facts) = source.edge(id) else {
            continue;
        };
        let Some(route) = view.edge_route(id) else {
            continue;
        };
        for (slot, anchor) in route.label_anchors.iter().enumerate() {
            let Some((text, placement)) = facts.label_at(slot) else {
                continue;
            };
            let Some(rect) = text_bounds(
                anchor.point,
                text,
                font_size,
                text_width(text, font_size, measure),
            )
            .and_then(|rect| rect.expand(3.0))
            .and_then(|rect| rect.to_view_rect(ViewportTransform::default())) else {
                continue;
            };
            labels.push(ExportLabel {
                edge: id,
                slot,
                text: text.into(),
                candidate: EdgeLabelCandidate::new(
                    ViewPoint::new(anchor.point.x, anchor.point.y),
                    rect.size,
                )
                .with_pinned(!placement.is_auto()),
            });
        }
    }
    let candidates: Vec<_> = labels.iter().map(|label| label.candidate).collect();
    // Resolve in unbounded world coordinates so world-space cropping never relocates labels.
    let placements = resolve_edge_label_rects(ViewRect::default(), &candidates, obstacles);
    let mut knockouts = LabelKnockouts::default();
    for (label, rect) in labels.iter().zip(placements) {
        let Some(rect) = rect
            .and_then(|rect| rect.to_canvas_rect(ViewportTransform::default()))
            .filter(|rect| scope.intersects(*rect))
        else {
            continue;
        };
        let Some(center) = rect.center() else {
            continue;
        };
        writeln!(
            output,
            "<g data-edge-label=\"{}\" data-label-slot=\"{}\">",
            label.edge, label.slot
        )
        .unwrap();
        rect_element(output, rect, &options.card_fill, None, 3);
        text_element(output, center, &label.text, font_size, options);
        output.push_str("</g>\n");
        include_canvas_rect(bounds, rect);
        knockouts.push(rect);
    }
    knockouts
}

fn export_path(commands: Vec<PathCommand>) -> EdgePath {
    EdgePath {
        commands,
        label: crate::EdgePathLabel {
            point: CanvasPoint::default(),
            offset_x: 0.0,
            offset_y: 0.0,
        },
    }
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

fn text_width(text: &str, font_size: f32, measure: Option<&SvgTextMeasurer<'_>>) -> f32 {
    text.lines()
        .map(|line| {
            if let Some(width) = measure.map(|measure| measure(line, font_size))
                && width.is_finite()
                && width > 0.0
            {
                return width;
            }
            let units: f32 = line
                .chars()
                .map(|ch| match ch as u32 {
                    // Combining marks, bidi controls, joiners and variation selectors.
                    0x0300..=0x036f
                    | 0x064b..=0x065f
                    | 0x200b..=0x200f
                    | 0x202a..=0x202e
                    | 0x2066..=0x2069
                    | 0xfe00..=0xfe0f
                    | 0x1f3fb..=0x1f3ff => 0.0,
                    // Hangul, CJK, kana, fullwidth forms, emoji and supplementary ideographs.
                    0x1100..=0x115f
                    | 0x2329..=0x232a
                    | 0x2600..=0x27bf
                    | 0x2e80..=0xa4cf
                    | 0xac00..=0xd7a3
                    | 0xf900..=0xfaff
                    | 0xfe10..=0xfe19
                    | 0xfe30..=0xfe6f
                    | 0xff01..=0xff60
                    | 0xffe0..=0xffe6
                    | 0x1f000..=0x1faff
                    | 0x20000..=0x3fffd => 1.0,
                    _ => 0.6,
                })
                .sum();
            units * font_size
        })
        .fold(0.0, f32::max)
}

fn text_bounds(center: CanvasPoint, text: &str, font_size: f32, width: f32) -> Option<CanvasRect> {
    if text.is_empty() || !center.is_finite() {
        return None;
    }
    let height = font_size * 1.2 * text.lines().count() as f32;
    let rect = CanvasRect::new(
        CanvasPoint::new(center.x - width * 0.5, center.y - height * 0.5),
        CanvasSize::new(width, height),
    );
    rect.is_positive_finite().then_some(rect)
}

fn text_element(
    output: &mut String,
    center: CanvasPoint,
    text: &str,
    font_size: f32,
    options: &SvgExportOptions,
) {
    let lines = text.lines();
    let line_count = lines.clone().count();
    let line_height = font_size * 1.2;
    write!(output, "<text text-anchor=\"middle\" dominant-baseline=\"central\" fill=\"{}\" font-family=\"{}\" font-size=\"{font_size}\">",
        xml(&options.text_color), xml(&options.font_family)).unwrap();
    for (index, line) in lines.enumerate() {
        let baseline = center.y + (index as f32 - (line_count as f32 - 1.0) * 0.5) * line_height;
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

struct SvgPathTag<'a> {
    attribute: &'a str,
    id: &'a str,
    key: &'a str,
    markers: [EdgeMarkerKind; 2],
    source_backoff: f32,
    target_backoff: f32,
}

impl<'a> SvgPathTag<'a> {
    fn new(attribute: &'a str, id: &'a str, key: &'a str) -> Self {
        Self {
            attribute,
            id,
            key,
            markers: [EdgeMarkerKind::None; 2],
            source_backoff: 0.,
            target_backoff: 0.,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_path(
    scene: &mut SvgScene,
    path: &EdgePath,
    flattened: Option<&[crate::EdgePathSegment]>,
    scope: &ExportScope,
    knockouts: &LabelKnockouts,
    style: &ResolvedSvgEdgeStyle<'_>,
    options: &SvgExportOptions,
    tag: SvgPathTag<'_>,
) {
    let SvgPathTag {
        attribute,
        id,
        key,
        markers: [source, target],
        source_backoff,
        target_backoff,
    } = tag;
    let shaft_radius = style.stroke_width.max(style.end_width.unwrap_or_default()) * 0.5;
    let Some(shaft_bounds) = path
        .conservative_bounds()
        .and_then(|rect| rect.expand(shaft_radius))
    else {
        return;
    };
    let start = path.commands.first().map(command_endpoint);
    let end = path.commands.last().map(command_endpoint);
    let ink = world_ink(
        path,
        [source, target],
        [
            style.stroke_width,
            style.end_width.unwrap_or(style.stroke_width),
        ],
        style.cap,
        source_backoff,
        target_backoff,
    );
    let marker_bounds = ink.markers.map(|shape| {
        shape?
            .cull_bounds
            .to_canvas_rect(ViewportTransform::default())
    });
    if !scope.intersects(shaft_bounds)
        && !marker_bounds
            .iter()
            .flatten()
            .any(|&marker| scope.intersects(marker))
    {
        return;
    }
    let paint_bounds = marker_bounds
        .iter()
        .flatten()
        .fold(shaft_bounds, |bounds, &marker| {
            bounds.union(marker).unwrap_or(bounds)
        });
    if style.opacity > 0.0 {
        include_canvas_rect(&mut scene.bounds, paint_bounds);
    }
    let output = &mut scene.edges;
    let definitions = &mut scene.definitions;
    let local_knockouts = knockouts.overlapping(paint_bounds);
    let needs_mask = !local_knockouts.is_empty()
        && (marker_bounds
            .iter()
            .flatten()
            .any(|marker| local_knockouts.iter().any(|rect| rect.intersects(*marker)))
            || match flattened {
                Some(flattened) => cuts_labels(flattened, shaft_radius, &local_knockouts),
                None => flatten_edge_path(path, EdgeFlattenOptions::default())
                    .ok()
                    .is_none_or(|flat| cuts_labels(&flat.segments, shaft_radius, &local_knockouts)),
            });
    let taper = style.end_width.filter(|w| *w != style.stroke_width);
    let bands = style
        .gradient_end_color
        .as_ref()
        .and(flattened)
        .filter(|s| s.len() > 1 && taper.is_none());
    let stroke = if let Some(target_color) = &style.gradient_end_color
        && bands.is_none()
    {
        let (start, end) = match (start, end) {
            (Some(start), Some(end)) if start != end => (start, end),
            _ => (
                paint_bounds.origin,
                CanvasPoint::new(paint_bounds.right(), paint_bounds.bottom()),
            ),
        };
        writeln!(definitions, "<linearGradient id=\"jf-{key}-gradient\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"><stop offset=\"0\" stop-color=\"{}\"/><stop offset=\"1\" stop-color=\"{}\"/></linearGradient>",
            start.x, start.y, end.x, end.y, xml(&style.stroke_color), xml(target_color)).unwrap();
        format!("url(#jf-{key}-gradient)")
    } else {
        xml(&style.stroke_color)
    };
    // Compose once so overlapping marker and shaft ink share opacity and label cuts.
    write!(
        output,
        "<g id=\"jf-{key}-ink\" opacity=\"{}\"",
        style.opacity
    )
    .unwrap();
    if needs_mask {
        writeln!(definitions, "<mask id=\"jf-{key}-labels\" maskUnits=\"userSpaceOnUse\" maskContentUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" style=\"mask-type:luminance\">",
            paint_bounds.left(), paint_bounds.top(), paint_bounds.size.width,
            paint_bounds.size.height).unwrap();
        rect_element(definitions, paint_bounds, "white", None, 0);
        for rect in &local_knockouts {
            rect_element(definitions, *rect, "black", None, 0);
        }
        definitions.push_str("</mask>\n");
        write!(output, " mask=\"url(#jf-{key}-labels)\"").unwrap();
    }
    output.push_str(">\n");
    let transparent_open = options.background.is_none()
        && ink
            .markers
            .iter()
            .flatten()
            .any(|s| s.fill_mode == crate::MarkerFillMode::BackgroundMask);
    if transparent_open {
        writeln!(definitions, "<mask id=\"jf-{key}-open\" maskUnits=\"userSpaceOnUse\" maskContentUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" style=\"mask-type:luminance\">",paint_bounds.left(),paint_bounds.top(),paint_bounds.size.width,paint_bounds.size.height).unwrap();
        rect_element(definitions, paint_bounds, "white", None, 0);
        for shape in ink
            .markers
            .iter()
            .flatten()
            .filter(|m| m.fill_mode == crate::MarkerFillMode::BackgroundMask)
        {
            definitions.push_str("<g fill=\"black\">");
            marker_geometry(definitions, shape);
            definitions.push_str("</g>\n");
        }
        definitions.push_str("</mask>\n");
    }
    let cap = match style.cap {
        StrokeCap::Butt => "butt",
        StrokeCap::Round => "round",
        StrokeCap::Square => "square",
    };
    let mut emit = |data: &str, stroke: &str, trim: f64| {
        write!(output,"<path {attribute}=\"{id}\" d=\"{data}\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"{}\" stroke-linecap=\"{cap}\" stroke-linejoin=\"round\"",style.stroke_width).unwrap();
        if let Some(array) = &style.dash_array {
            write!(
                output,
                " stroke-dasharray=\"{}\" stroke-dashoffset=\"{}\"",
                xml(array),
                style.dash_offset + trim as f32
            )
            .unwrap();
        }
        if transparent_open {
            write!(output, " mask=\"url(#jf-{key}-open)\"").unwrap();
        }
        output.push_str("/>\n");
    };
    if let Some(end) = taper {
        let mut scratch = crate::StrokeWalkScratch::default();
        crate::flatten_edge_path_to_screen_into(
            &path.commands,
            ViewportTransform::default(),
            0.1,
            &mut scratch,
        );
        let total: f64 = scratch.screen_segments.iter().map(|s| s.2).sum();
        let clip = ViewRect::new(
            ViewPoint::new(paint_bounds.left(), paint_bounds.top()),
            ViewSize::new(paint_bounds.size.width, paint_bounds.size.height),
        );
        let extent = ink.trim..total - ink.end_trim;
        let gaps = svg_dash_gaps(
            style.dash_array.as_deref(),
            style.dash_offset,
            extent.clone(),
        );
        let mut data = String::new();
        crate::stroke::walk_visible_stroke_runs_with_gaps(
            &scratch.screen_segments,
            extent,
            clip,
            &[],
            &gaps,
            None,
            0.,
            crate::MAX_VISIBLE_DASHES,
            |run| {
                crate::solve_ribbon_sections(
                    run,
                    style.cap,
                    |d| {
                        0.5 * (style.stroke_width + (end - style.stroke_width) * (d / total) as f32)
                    },
                    |sections| {
                        for (i, p) in crate::ribbon_outline_polygon(sections).iter().enumerate() {
                            write!(data, "{}{} {}", if i == 0 { 'M' } else { 'L' }, p.x, p.y)
                                .unwrap();
                        }
                        data.push('Z');
                    },
                );
            },
        );
        write!(
            output,
            r#"<path {attribute}="{id}" d="{data}" fill="{stroke}" stroke="none""#
        )
        .unwrap();
        if transparent_open {
            write!(output, r#" mask="url(#jf-{key}-open)""#).unwrap();
        }
        output.push_str("/>\n");
    } else if let (Some(segments), Some(target)) = (bands, &style.gradient_end_color) {
        // Extend each gradient axis to the full arc length. SVG then samples
        // the correct subrange for any CSS color, including named colors.
        let vector = |s: &crate::EdgePathSegment| {
            (
                f64::from(s.to.x) - f64::from(s.from.x),
                f64::from(s.to.y) - f64::from(s.from.y),
            )
        };
        let total: f64 = segments
            .iter()
            .map(|s| {
                let (x, y) = vector(s);
                x.hypot(y)
            })
            .sum();
        let mut base = 0f64;
        for (i, segment) in segments.iter().enumerate() {
            let (dx, dy) = vector(segment);
            let length = dx.hypot(dy);
            let start = base.max(ink.trim);
            let end = (base + length).min(total - ink.end_trim);
            if start < end && length > 0. {
                let at = |d: f64| {
                    (
                        f64::from(segment.from.x) + (d - base) * dx / length,
                        f64::from(segment.from.y) + (d - base) * dy / length,
                    )
                };
                let (x1, y1) = at(0.);
                let (x2, y2) = at(total);
                let name = format!("jf-{key}-gradient-{i}");
                writeln!(definitions,r#"<linearGradient id="{name}" gradientUnits="userSpaceOnUse" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}"><stop offset="0" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient>"#,xml(&style.stroke_color),xml(target)).unwrap();
                let (x, y) = at(start);
                let (u, v) = at(end);
                emit(
                    &format!("M{x} {y}L{u} {v}"),
                    &format!("url(#{name})"),
                    start,
                );
            }
            base += length;
        }
    } else {
        emit(&ink.shaft, &stroke, ink.trim);
    }
    for ((end, kind, color), shape) in [
        ("start", source, style.stroke_color.as_ref()),
        (
            "end",
            target,
            style
                .gradient_end_color
                .as_deref()
                .unwrap_or(&style.stroke_color),
        ),
    ]
    .into_iter()
    .zip(ink.markers)
    {
        if let (Some(name), Some(shape)) = (marker_name(kind), shape) {
            let color = xml(color);
            let (stroke, fill) = match shape.fill_mode {
                crate::MarkerFillMode::Fill => ("none", color.clone()),
                crate::MarkerFillMode::Stroke => (color.as_str(), "none".into()),
                crate::MarkerFillMode::BackgroundMask => (
                    color.as_str(),
                    xml(options.background.as_deref().unwrap_or("none")),
                ),
            };
            write!(output,"<g data-marker-{end}=\"{name}\" stroke=\"{stroke}\" fill=\"{fill}\" stroke-width=\"{}\" stroke-linecap=\"{cap}\" stroke-linejoin=\"round\">",shape.stroke_width_px).unwrap();
            marker_geometry(output, &shape);
            output.push_str("</g>\n");
        }
    }
    output.push_str("</g>\n");
}

fn cuts_labels(
    path: &[crate::EdgePathSegment],
    shaft_radius: f32,
    knockouts: &[CanvasRect],
) -> bool {
    let clearance = shaft_radius + crate::routing::DEFAULT_EDGE_FLATTEN_ERROR;
    let knockouts: Vec<_> = knockouts
        .iter()
        .filter_map(|rect| rect.expand(clearance))
        .filter_map(|rect| rect.to_view_rect(ViewportTransform::default()))
        .collect();
    path.iter().any(|segment| {
        if segment.from == segment.to {
            return false;
        }
        let points = [
            ViewPoint::new(segment.from.x, segment.from.y),
            ViewPoint::new(segment.to.x, segment.to.y),
        ];
        let spans = knockout_polyline_spans(&points, &[0.0, 1.0], &knockouts);
        !matches!(spans.as_slice(), [(_, distances)] if distances.as_slice() == [0.0, 1.0])
    })
}

fn command_endpoint(command: &PathCommand) -> CanvasPoint {
    match command {
        PathCommand::MoveTo(point) | PathCommand::LineTo(point) => *point,
        PathCommand::CubicTo { to, .. } => *to,
    }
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
        EdgeMarkerKind::CrowFoot => Some("crow-foot"),
    }
}

// Emit in the same user coordinate system as the shaft. SVG marker orientation
// would follow the *trimmed* endpoint rather than the original marker chord.
fn marker_geometry(output: &mut String, shape: &crate::MarkerShape) {
    use crate::MarkerGeometry::*;
    let mut line = |points: &[ViewPoint], closed: bool| {
        output.push_str("<path d=\"");
        for (i, p) in points.iter().enumerate() {
            write!(output, "{}{} {}", if i == 0 { 'M' } else { 'L' }, p.x, p.y).unwrap();
        }
        if closed {
            output.push('Z');
        }
        output.push_str("\"/>");
    };
    match &shape.geometry {
        Bar(p) => line(p, false),
        Arrow(p) => line(p, false),
        Triangle(p) => line(p, true),
        Diamond(p) => line(p, true),
        CrowFoot(tines) => {
            for tine in tines {
                line(tine, false)
            }
        }
        Circle {
            center,
            outer_radius_px,
            stroke_radius_px,
        } => {
            let r = if shape.fill_mode == crate::MarkerFillMode::Fill {
                outer_radius_px
            } else {
                stroke_radius_px
            };
            write!(
                output,
                "<circle cx=\"{}\" cy=\"{}\" r=\"{r}\"/>",
                center.x, center.y
            )
            .unwrap();
        }
    }
}
struct WorldInk {
    shaft: String,
    trim: f64,
    end_trim: f64,
    markers: [Option<crate::MarkerShape>; 2],
}

/// SVG samples at distance + offset. Build the off intervals once, including
/// any partial first period, then walk the original path without resetting phase.
fn svg_dash_gaps(
    array: Option<&str>,
    offset: f32,
    extent: std::ops::Range<f64>,
) -> Vec<std::ops::Range<f64>> {
    let Some(array) = array else {
        return Vec::new();
    };
    let mut pattern = Vec::new();
    for token in array
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
    {
        let Ok(n) = token.strip_suffix("px").unwrap_or(token).parse::<f64>() else {
            return Vec::new();
        };
        if !n.is_finite() || n < 0. {
            return Vec::new();
        }
        pattern.push(n);
    }
    if pattern.len() % 2 == 1 {
        pattern.extend_from_within(..);
    }
    let period: f64 = pattern.iter().sum();
    if period <= 0. || !period.is_finite() || extent.is_empty() {
        return Vec::new();
    }
    let mut cursor = extent.start - (extent.start + f64::from(offset)).rem_euclid(period);
    let mut gaps = Vec::new();
    for pair in pattern
        .as_chunks::<2>()
        .0
        .iter()
        .cycle()
        .take(crate::MAX_VISIBLE_DASHES)
    {
        let left = cursor + pair[0];
        cursor = left + pair[1];
        let gap = left.max(extent.start)..cursor.min(extent.end);
        if !gap.is_empty() {
            gaps.push(gap);
        }
        if cursor >= extent.end {
            return gaps;
        }
    }
    // Do not turn the unvisited tail of a pathological pattern into solid ink.
    gaps.push(cursor.max(extent.start)..extent.end);
    gaps
}

fn world_ink(
    path: &EdgePath,
    kinds: [EdgeMarkerKind; 2],
    [start_width, end_width]: [f32; 2],
    cap: StrokeCap,
    source_backoff: f32,
    target_backoff: f32,
) -> WorldInk {
    let plain = || WorldInk {
        shaft: path_data(&path.commands),
        trim: 0.,
        end_trim: 0.,
        markers: [None; 2],
    };
    if kinds == [EdgeMarkerKind::None; 2] && source_backoff == 0. {
        return plain();
    }
    let identity = ViewportTransform::default();
    let mut scratch = crate::StrokeWalkScratch::default();
    if crate::flatten_edge_path_to_screen_into(&path.commands, identity, 0.1, &mut scratch)
        .is_none()
    {
        return plain();
    }
    let pieces: Vec<_> = path
        .commands
        .windows(2)
        .filter_map(|pair| {
            let a = command_endpoint(&pair[0]);
            let b = command_endpoint(&pair[1]);
            if matches!(pair[1], PathCommand::MoveTo(_)) {
                return None;
            }
            let cubic = crate::ScreenCubic::project(identity, &[PathCommand::MoveTo(a), pair[1]])
                .and_then(crate::ScreenCubic::measure);
            let length = cubic.map_or_else(
                || (f64::from(b.x) - f64::from(a.x)).hypot(f64::from(b.y) - f64::from(a.y)),
                |c| c.length(),
            );
            (length > 0.).then_some((a, b, cubic, length))
        })
        .collect();
    let total = pieces.iter().map(|p| p.3).sum();
    let Some(interval) = crate::resolve_edge_stroke_interval_with_cap(
        total,
        f64::from(source_backoff),
        0.,
        1.,
        1.,
        kinds[0],
        kinds[1],
        start_width,
        end_width,
        cap,
        target_backoff,
    ) else {
        return plain();
    };
    let single_cubic = match pieces.as_slice() {
        [(_, _, Some(curve), _)] => Some(curve),
        _ => None,
    };
    let poses = crate::resolve_edge_marker_poses(
        &path.commands,
        &scratch.screen_segments,
        &interval,
        single_cubic,
        1.0,
        (source_backoff, target_backoff),
    );
    let markers = [
        poses[0].and_then(|pose| {
            crate::resolve_marker_shape(
                kinds[0],
                pose,
                start_width,
                crate::MarkerShapeOptions {
                    cap,
                    ..Default::default()
                },
            )
        }),
        poses[1].and_then(|pose| {
            crate::resolve_marker_shape(
                kinds[1],
                pose,
                end_width,
                crate::MarkerShapeOptions {
                    cap,
                    ..Default::default()
                },
            )
        }),
    ];
    let mut shaft = String::new();
    let mut base = 0.;
    let mut previous = None;
    for (a, b, cubic, length) in pieces {
        let start = (interval.shaft.start - base).max(0.);
        let end = (interval.shaft.end - base).min(length);
        base += length;
        if start >= end {
            continue;
        }
        let at = |d: f64| {
            let t = d / length;
            let lerp = |x: f32, y: f32| (f64::from(x) * (1. - t) + f64::from(y) * t) as f32;
            ViewPoint::new(lerp(a.x, b.x), lerp(a.y, b.y))
        };
        let (from, to, controls) = if let Some(curve) = cubic {
            let Some(crate::ScreenCubic([from, c1, c2, to])) = curve.trim(start..end) else {
                continue;
            };
            (from, to, Some((c1, c2)))
        } else {
            (at(start), at(end), None)
        };
        if previous != Some(from) {
            write!(shaft, "M{} {}", from.x, from.y).unwrap();
        }
        if let Some((c1, c2)) = controls {
            write!(
                shaft,
                "C{} {} {} {} {} {}",
                c1.x, c1.y, c2.x, c2.y, to.x, to.y
            )
            .unwrap();
        } else {
            write!(shaft, "L{} {}", to.x, to.y).unwrap();
        }
        previous = Some(to);
    }
    WorldInk {
        shaft,
        trim: interval.shaft.start,
        end_trim: total - interval.shaft.end,
        markers,
    }
}

#[cfg(test)]
mod trunk_export_tests {
    use super::*;
    #[test]
    fn tapered_dashes_use_svg_phase_and_the_entire_period() {
        let gaps = |s, d| svg_dash_gaps(Some(s), d, 0.0..20.0);
        assert_eq!(gaps("5", 0.), [5.0..10.0, 15.0..20.0]);
        assert_eq!(gaps("8,3 2,3", 0.), [8.0..11.0, 13.0..16.0]);
        assert_eq!(gaps("5", 2.), [3.0..8.0, 13.0..18.0]);
        assert_eq!(gaps("5", -2.), [0.0..2.0, 7.0..12.0, 17.0..20.0]);
        assert_eq!(gaps("3 1 2", 0.), gaps("3 1 2 3 1 2", 0.));
        assert_eq!(
            svg_dash_gaps(Some("5"), 2., 4.0..18.0),
            [4.0..8.0, 13.0..18.0]
        );
    }
    #[test]
    fn world_markers_use_local_width_and_butt_trim() {
        let path = export_path(vec![
            PathCommand::MoveTo(CanvasPoint::default()),
            PathCommand::LineTo(CanvasPoint::new(100., 0.)),
        ]);
        let style = SvgEdgeStyle::new()
            .with_taper(12., 2.)
            .with_cap(StrokeCap::Butt);
        let kinds = [EdgeMarkerKind::Arrow; 2];
        let ink = world_ink(
            &path,
            kinds,
            [style.stroke_width.unwrap(), style.end_width.unwrap()],
            style.cap.unwrap(),
            0.,
            0.,
        );
        let metrics = crate::marker_metrics(kinds[1], 1., 1.);
        for (i, width) in [12., 2.].into_iter().enumerate() {
            let marker = ink.markers[i].unwrap();
            assert_eq!(marker.cap, StrokeCap::Butt);
            assert_eq!(
                marker.stroke_width_px,
                crate::resolve_marker_stroke_width(kinds[i], metrics, width)
            );
        }
        assert_eq!(ink.end_trim, f64::from(metrics.shaft_trim_px));
    }
}
