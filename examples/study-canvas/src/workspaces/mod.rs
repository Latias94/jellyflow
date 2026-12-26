//! Independent documents sharing the GPUI adapter. Each example supplies its own
//! topology and world decorations. Canvas state stays out of the payload.
mod argument;
mod controls;
mod graph;
mod matrix;
mod render;
#[cfg(test)]
mod tests;
mod timeline;
mod tree;
use controls::button;
use gpui_kit::{
    AppContext as _, Context, Div, Entity, FontFeatures, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, PathBuilder, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextAlign, TextRun, Window, div, fill,
    prelude::FluentBuilder as _, px, rgb, rgba,
};
use jellyflow::{
    AdornmentPlacement, CanvasEvent, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, Edge,
    EdgeLabelPlacement, EdgeMarkerKind, EdgeRoute, EmphasisMode, Graph, GraphStore, Node,
    NodeEmphasis, NodeId, NodeLayer, RevealOptions, RevealReturnStack, RevealTarget, ViewEdgeId,
    ViewPoint, ViewRect, ViewSize,
};
use jellyflow_gpui_kit::{
    CanvasAppearance, CanvasPaintContext, CanvasPaintLayer, EdgeStyle, EdgeStyleTarget, FlowCanvas,
    FlowCanvasEvent, MiniMapPlacement, NodeAdornment, NodeAdornmentContext, NodeRenderContext,
    canvas_layer_painter, edge_label_renderer, edge_style_resolver, node_adornment_renderer,
    node_hover_chrome_renderer, node_renderer_mut,
};
use jellyflow_layout::{LayoutApplyOptions, LayoutRequest, LayoutScratch, layout};
use jellyflow_mindmap::{
    CompactionOptions, MindmapPolicy, begin_peek_reveal_compacted, end_peek_reveal_compacted,
    pop_reveal_return_compacted,
};
use render::{FOLD_SLOT, render_adornments, render_card};
pub(crate) use render::{branch_tip, zoom_symbol};
#[cfg(test)]
pub(crate) use tests::assert_drag_before_return;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WorkspaceKind {
    Clusters,
    ExtractionTree,
    KnowledgeGraph,
    ArgumentFlow,
    SynthesisMatrix,
    GenealogyTimeline,
}
use WorkspaceKind::*;
impl WorkspaceKind {
    pub fn all() -> [Self; 6] {
        [
            Clusters,
            ExtractionTree,
            KnowledgeGraph,
            ArgumentFlow,
            SynthesisMatrix,
            GenealogyTimeline,
        ]
    }
    pub fn slug(self) -> &'static str {
        match self {
            Clusters => "clusters",
            ExtractionTree => "tree",
            KnowledgeGraph => "graph",
            ArgumentFlow => "argument",
            SynthesisMatrix => "matrix",
            GenealogyTimeline => "timeline",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Clusters => "Clusters",
            ExtractionTree => "Tree",
            KnowledgeGraph => "Graph",
            ArgumentFlow => "Argument",
            SynthesisMatrix => "Matrix",
            GenealogyTimeline => "Timeline",
        }
    }
    pub fn subtitle(self) -> &'static str {
        match self {
            Clusters => "Close reading & excerpts",
            ExtractionTree => "Chapter 4   /   Memory architecture & systems",
            KnowledgeGraph => "Literature synthesis   /   Cognition and language",
            ArgumentFlow => "Causal logic   /   AI in education",
            SynthesisMatrix => "Literature review   /   Language models",
            GenealogyTimeline => "Academic genealogy   /   2012–2025+",
        }
    }
    pub fn from_slug(s: &str) -> Option<Self> {
        Self::all().into_iter().find(|k| k.slug() == s)
    }
    fn build(self, measure: impl Fn(&str) -> CanvasSize) -> Scene {
        match self {
            ExtractionTree => tree::build(),
            KnowledgeGraph => graph::build(),
            ArgumentFlow => argument::build(measure),
            SynthesisMatrix => matrix::build(),
            GenealogyTimeline => timeline::build(),
            Clusters => Scene::new(Document::new(), "Reader workspace"),
        }
    }
    fn profile(self) -> CanvasProfile {
        let mut p = if self == ExtractionTree {
            tree::profile()
        } else {
            CanvasProfile::spatial_hypertext()
        };
        p.bindings.branch_shortcuts = self == ExtractionTree;
        p.text = jellyflow::TextDragPolicy::SelectWhenSelected;
        p.scene.minimap.placement = MiniMapPlacement::Hidden;
        p.scene.compact_zoom = Some(0.29);
        p.scene.overview_zoom = Some(0.16);
        p.scene.lod_hysteresis = 0.04;
        p.scene.keep_selected_full_lod = true;
        p = p.with_motion_preset(jellyflow::MotionPreset::Snappy);
        let (top, bottom) = match self {
            ArgumentFlow => (12., 78.),
            GenealogyTimeline => (54., 68.),
            KnowledgeGraph => (14., 54.),
            _ => (0., 0.),
        };
        p.camera.safe_insets = jellyflow::ViewInsets::new(top, 0., bottom, 0.);
        if self == KnowledgeGraph {
            p.scene.parallel_edge_spacing = 46.0;
            p.scene.edge_crossings = jellyflow::EdgeCrossingPolicy::Halo {
                width_px: 14.,
                max_crossings: 128,
            };
        }
        p
    }
}
pub(crate) fn tabular() -> FontFeatures {
    #[cfg(feature = "gpui-fast")]
    {
        FontFeatures::new([(gpui_kit::FontFeatureTag::expect_valid(*b"tnum"), 1)])
    }
    #[cfg(not(feature = "gpui-fast"))]
    {
        FontFeatures(vec![("tnum".into(), 1)].into())
    }
}
const BLUE: u32 = 0x4263ac;
const TEAL: u32 = 0x147b66;
const ROSE: u32 = 0xb64b60;
const GOLD: u32 = 0xa46712;
const PURPLE: u32 = 0x7752af;
const INK: u32 = 0x243249;
const MUTED: u32 = 0x546579;
fn tint(color: u32, alpha: u8) -> Hsla {
    rgba((color << 8) | u32::from(alpha)).into()
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> CanvasRect {
    CanvasRect::new(CanvasPoint::new(x, y), CanvasSize::new(w, h))
}

#[derive(Clone, Copy, PartialEq)]
enum Face {
    Card,
    Hub,
    Gold,
    Chapter,
    Topic,
    Claim,
    Letters,
    Paper,
    Milestone,
    Breakthrough,
    Panel,
    Lane,
    Zone,
}
#[derive(Clone)]
struct Card {
    title: &'static str,
    body: String,
    tags: &'static [&'static str],
    color: u32,
    face: Face,
}
impl Card {
    fn new(title: &'static str, body: &'static str, color: u32) -> Self {
        Self {
            title,
            body: body.into(),
            color,
            tags: &[],
            face: Face::Card,
        }
    }
    fn tags(mut self, tags: &'static [&'static str]) -> Self {
        self.tags = tags;
        self
    }
    fn face(mut self, face: Face) -> Self {
        self.face = face;
        self
    }
    fn at(self, b: CanvasRect) -> Node<Self> {
        let frame = matches!(self.face, Face::Panel | Face::Lane | Face::Zone);
        let mut node = Node::new("research", b.origin, self).with_fixed_size(b.size);
        if frame {
            node.is_container = true;
            node.z_index = -1;
            node.selectable = Some(false);
            node.draggable = Some(false);
        }
        node
    }
}
#[derive(Default, Clone)]
struct Wire {
    color: u32,
    dashed: bool,
}
type Document = Graph<Card, Wire>;
type Store = GraphStore<Card, Wire>;
fn wire(a: NodeId, b: NodeId, color: u32) -> Edge<Wire> {
    let mut e = Edge::between_nodes(a, b)
        .with_route(EdgeRoute::bezier_with_curvature(0.35))
        .with_target_marker(EdgeMarkerKind::ArrowClosed);
    e.data = Wire {
        color,
        dashed: false,
    };
    e
}
fn bounds(n: &Node<Card>) -> CanvasRect {
    CanvasRect::new(n.pos, n.sizing.resolve(None, CanvasSize::default()))
}
struct Scene {
    graph: Document,
    derived_routes: Vec<jellyflow::DerivedEdgeRoute>,
    filters: Vec<(&'static str, Vec<NodeId>)>,
    legend: &'static str,
    timeline: Option<timeline::Axis>,
    matrix: Option<jellyflow_layout::MatrixGeometry>,
    extra_bounds: Option<fn(&Document) -> Option<CanvasRect>>,
    paint: fn(&Document, &mut Painter<'_>),
}
impl Scene {
    fn new(graph: Document, legend: &'static str) -> Self {
        Self {
            graph,
            derived_routes: vec![],
            legend,
            filters: vec![],
            timeline: None,
            matrix: None,
            extra_bounds: None,
            paint: |_, _| {},
        }
    }
}
fn apply_layout(graph: Document, result: jellyflow_layout::LayoutResult, routes: bool) -> Document {
    let changes = result.into_changes(
        &graph,
        &LayoutApplyOptions::geometry().with_edge_routes(routes),
    );
    let mut store = Store::new(graph);
    if let Err(error) = store.apply_changes(&changes) {
        eprintln!("Could not apply research layout: {error}");
    }
    store.graph().clone()
}

// All decorations use the active canvas transform and clip, including text metrics.
struct Painter<'a> {
    frame: &'a CanvasPaintContext,
    window: &'a mut Window,
    labels: Vec<(gpui_kit::ShapedLine, gpui_kit::Bounds<gpui_kit::Pixels>)>,
}
impl Painter<'_> {
    fn path(&mut self, points: &[(f32, f32)], color: Hsla, solid_fill: bool, dashed: bool) {
        let z = self.frame.zoom();
        let mut path = if solid_fill {
            PathBuilder::fill()
        } else {
            PathBuilder::stroke(px(z.max(0.8)))
        };
        if dashed {
            path = path.dash_array(&[px(6. * z), px(5. * z)]);
        }
        for (i, &(x, y)) in points.iter().enumerate() {
            let Some(p) = self.frame.canvas_to_window(CanvasPoint::new(x, y)) else {
                return;
            };
            if i == 0 {
                path.move_to(p);
            } else {
                path.line_to(p);
            }
        }
        if solid_fill {
            path.close();
        }
        if let Ok(path) = path.build() {
            self.window.paint_path(path, color);
        }
    }
    fn line(&mut self, a: (f32, f32), b: (f32, f32), ink: Hsla, dashed: bool) {
        self.path(&[a, b], ink, false, dashed);
    }
    fn panel(&mut self, r: CanvasRect, color: Hsla, radius: f32) {
        if let Some(b) = self.frame.canvas_rect_to_window(r) {
            self.window
                .paint_quad(fill(b, color).corner_radii(px(radius * self.frame.zoom())));
        }
    }
    fn dashed_rect(&mut self, r: CanvasRect, color: u32) {
        let (x, y, w, h) = (r.left(), r.top(), r.right(), r.bottom());
        self.panel(r, tint(color, 14), 12.);
        self.path(
            &[
                (x + 10., y),
                (w - 10., y),
                (w - 3., y + 3.),
                (w, y + 10.),
                (w, h - 10.),
                (w - 3., h - 3.),
                (w - 10., h),
                (x + 10., h),
                (x + 3., h - 3.),
                (x, h - 10.),
                (x, y + 10.),
                (x + 3., y + 3.),
                (x + 10., y),
            ],
            tint(color, 135),
            false,
            true,
        );
    }
    fn chevron(&mut self, r: CanvasRect, color: u32) {
        let (x, y, w, h) = (r.left(), r.top(), r.right(), r.bottom());
        let mid = (h + y) / 2.;
        self.path(
            &[
                (x, y),
                (w - 12., y),
                (w, mid),
                (w - 12., h),
                (x, h),
                (x + 12., mid),
            ],
            tint(color, 34),
            true,
            false,
        );
    }
    fn text(&mut self, text: &str, r: CanvasRect, size: f32, color: u32) {
        let Some(b) = self.frame.canvas_rect_to_window(r) else {
            return;
        };
        let line = shape(self.window, text, size * self.frame.zoom(), color);
        self.labels.push((line, b));
    }
}
fn shape(window: &Window, text: &str, size: f32, color: u32) -> gpui_kit::ShapedLine {
    let mut font = window.text_style().font();
    font.weight = FontWeight::SEMIBOLD;
    let run = TextRun {
        len: text.len(),
        font,
        color: rgb(color).into(),
        ..Default::default()
    };
    window
        .text_system()
        .shape_line(text.to_owned().into(), px(size), &[run], None)
}
fn relation_id(edge: jellyflow::EdgeId, index: usize) -> String {
    format!("relation-{edge}-{index}")
}
const LABEL_FONT: f32 = 14.;
fn label_size(window: &Window, text: &str) -> CanvasSize {
    CanvasSize::new(
        f32::from(shape(window, text, LABEL_FONT, INK).width).ceil() + 24.,
        26.,
    )
}

pub(crate) fn escape_focus_or_selection<S: jellyflow::GraphCommandTarget + 'static>(
    canvas: &Entity<FlowCanvas<S>>,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> bool {
    canvas.update(cx, |canvas, cx| {
        let focused = canvas.engine().view().focus_root().is_some();
        if focused {
            canvas.set_focus_root(None, window, cx);
            true
        } else {
            canvas.clear_selection(cx)
        }
    })
}

pub(crate) fn can_restore(
    gesture: bool,
    pending_drag: bool,
    owns_text: impl FnOnce() -> bool,
) -> bool {
    !gesture && !pending_drag && !owns_text()
}

enum EscapeTarget {
    Canvas,
    Sidebar,
    Workspace,
}

fn escape_target(
    gesture: bool,
    dragging: bool,
    owns_text: impl FnOnce() -> bool,
    sidebar_open: bool,
) -> EscapeTarget {
    if !can_restore(gesture, dragging, owns_text) {
        EscapeTarget::Canvas
    } else if sidebar_open {
        EscapeTarget::Sidebar
    } else {
        EscapeTarget::Workspace
    }
}

pub(crate) fn peek_options() -> RevealOptions {
    RevealOptions::default()
        .with_allow_exit_focus_root(true)
        .with_restore_selection(true)
}

pub(crate) fn begin_peek_with_layout<S: jellyflow::GraphCommandTarget + 'static>(
    canvas: &mut FlowCanvas<S>,
    policy: &MindmapPolicy,
    node: NodeId,
    compaction: CompactionOptions,
    cx: &mut Context<FlowCanvas<S>>,
) -> bool {
    canvas.sync_now(cx);
    let shown = begin_peek_reveal_compacted(
        canvas.source().read(cx),
        &mut canvas.engine_mut(),
        policy,
        &mut LayoutScratch::default(),
        RevealTarget::Node(node),
        peek_options(),
        compaction,
        None,
    )
    .is_ok_and(|result| result.is_some());
    if shown {
        cx.notify();
    }
    shown
}

pub(crate) fn end_peek_with_layout<S: jellyflow::GraphCommandTarget + 'static>(
    canvas: &mut FlowCanvas<S>,
    policy: &MindmapPolicy,
    compaction: CompactionOptions,
    cx: &mut Context<FlowCanvas<S>>,
) -> bool {
    canvas.sync_now(cx);
    let ended = end_peek_reveal_compacted(
        canvas.source().read(cx),
        &mut canvas.engine_mut(),
        policy,
        &mut LayoutScratch::default(),
        compaction,
        None,
    )
    .is_ok_and(|result| result.is_some());
    if ended {
        cx.notify();
    }
    ended
}

pub(crate) struct Research {
    kind: WorkspaceKind,
    store: Entity<Store>,
    canvas: Entity<FlowCanvas<Store>>,
    filters: Vec<(&'static str, Vec<NodeId>)>,
    active: usize,
    legend: &'static str,
    returns: RevealReturnStack<Option<NodeId>>,
    review: Option<NodeId>,
    peek: Option<NodeId>,
    editor: Option<tree::Editor>,
    report: Option<NodeId>,
    timeline: Option<timeline::Axis>,
    extra_bounds: Option<fn(&Document) -> Option<CanvasRect>>,
    last_viewport_size: ViewSize,
    sizes: std::collections::BTreeMap<NodeId, CanvasSize>,
}
impl Research {
    pub fn new(kind: WorkspaceKind, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Scene {
            graph,
            derived_routes,
            filters,
            legend,
            paint,
            timeline,
            matrix,
            extra_bounds,
        } = kind.build(|text| label_size(window, text));
        let initial_extra_bounds = extra_bounds
            .and_then(|compute| compute(&graph))
            .or_else(|| matrix.as_ref().map(|m| m.bounds));
        let report = graph
            .nodes
            .values()
            .find(|n| n.data.face == Face::Letters)
            .map(|n| n.id);
        let store = cx.new(|_| {
            let mut store = Store::new(graph);
            let mut policy = store.policy();
            policy.allow_duplicate_node_edges = kind == KnowledgeGraph;
            policy.default_deletable = false;
            store.set_policy(policy);
            store
        });
        let guides = timeline.clone();
        let matrix_grid = matrix.clone();
        let labels = cx.weak_entity();
        let canvas = cx.new(|cx| {
            let mut appearance = CanvasAppearance::default().with_comfortable_hit_targets();
            appearance.theme.surface.background = rgb(match kind {
                ExtractionTree | SynthesisMatrix => 0xf9f8f4,
                ArgumentFlow => 0xfbf9f2,
                _ => 0xf8fafd,
            })
            .into();
            appearance.theme.surface.grid = tint(MUTED, 50);
            appearance.theme.surface.grid_major = tint(MUTED, 68);
            appearance.theme.edges.background = appearance.theme.surface.background;
            appearance.background = jellyflow_gpui_kit::CanvasBackground::dots(22., 1.);
            let renderer = node_renderer_mut(move |store: &Entity<Store>, ctx, _, cx| {
                store
                    .read(cx)
                    .graph()
                    .nodes
                    .get(&ctx.item.id)
                    .map_or_else(div, |n| {
                        ctx.set_accessible_label(n.data.title);
                        render_card(kind, &n.data, ctx)
                    })
            });
            let mut canvas = FlowCanvas::new(kind.slug(), store.clone(), renderer, cx)
                .with_profile(kind.profile())
                .with_hull_style_resolver(move |store, id, cx| {
                    use jellyflow::ContainerHullOverride;
                    if kind != KnowledgeGraph {
                        return ContainerHullOverride::Inherit;
                    }
                    let Some(node) = store.read(cx).graph().nodes.get(&id) else {
                        return ContainerHullOverride::Inherit;
                    };
                    let color = node.data.color;
                    ContainerHullOverride::Style(jellyflow::ContainerHullStyle {
                        fill: Some(tint(color, 16)),
                        stroke: Some(tint(color, 180)),
                        stroke_width: 1.4,
                        dash: Some([6., 5.]),
                    })
                })
                .with_node_adornment_renderer(node_adornment_renderer(
                    move |store: &Entity<Store>, ctx: &NodeAdornmentContext, _, cx| {
                        let Some(node) = store.read(cx).graph().nodes.get(&ctx.item.id) else {
                            return Vec::new();
                        };
                        render_adornments(
                            kind,
                            ctx.is_slot_hovered(FOLD_SLOT),
                            &node.data,
                            &ctx.item,
                            ctx.zoom,
                            ctx.hull_top_right,
                        )
                    },
                ))
                .with_appearance(appearance)
                .with_layer_painter(canvas_layer_painter(
                    move |store: &Entity<Store>, frame, window, cx| {
                        let mut painter = Painter {
                            frame,
                            window,
                            labels: vec![],
                        };
                        if let Some(axis) = &guides {
                            axis.paint(&mut painter);
                        }
                        if let Some(grid) = &matrix_grid {
                            matrix::paint_grid(grid, &mut painter);
                        }
                        paint(store.read(cx).graph(), &mut painter);
                        for (line, b) in painter.labels {
                            let _ = line.paint(
                                gpui_kit::point(
                                    b.origin.x,
                                    b.origin.y
                                        + (b.size.height - line.ascent - line.descent * 0.3) * 0.5,
                                ),
                                line.ascent + line.descent,
                                TextAlign::Center,
                                Some(b.size.width),
                                window,
                                cx,
                            );
                        }
                    },
                ))
                .with_edge_style_resolver(edge_style_resolver(
                    move |store: &Entity<Store>, target, cx| {
                        let graph = store.read(cx).graph();
                        let EdgeStyleTarget::Edge { item, .. } = target else {
                            return EdgeStyle::default();
                        };
                        let jellyflow::EdgePaintItem {
                            source,
                            target,
                            view_edge,
                            ..
                        } = *item;
                        let Some((source, target)) =
                            graph.nodes.get(&source).zip(graph.nodes.get(&target))
                        else {
                            return EdgeStyle::default();
                        };
                        let (a, b) = (source.data.color, target.data.color);
                        let wire = match view_edge {
                            ViewEdgeId::Authored(id) => graph.edges.get(&id).map(|e| &e.data),
                            _ => None,
                        };
                        let style = EdgeStyle::default()
                            .with_width(1.9)
                            .with_color(tint(wire.map_or(b, |w| w.color), 193))
                            .with_source_marker_color(rgb(a).into())
                            .with_target_marker_color(rgb(b).into());
                        let style = match kind {
                            KnowledgeGraph => style.with_label_knockout(6.),
                            GenealogyTimeline => style.with_label_knockout(5.),
                            _ => style,
                        };
                        if wire.is_some_and(|w| w.dashed) {
                            style.with_dash(7., 5.)
                        } else {
                            style.with_solid()
                        }
                    },
                ))
                .with_edge_label_renderer(edge_label_renderer(
                    move |store: &Entity<Store>, ctx, window, cx| {
                        let Some(label) = ctx.label.as_deref() else {
                            return div().into_any_element();
                        };
                        let Some(e) = store.read(cx).graph().edges.get(&ctx.item.edge) else {
                            return div().into_any_element();
                        };
                        let (a, b, c) = (e.source, e.target, e.data.color);
                        let z = ctx.zoom;
                        let size = if kind == ArgumentFlow {
                            label_size(window, label)
                        } else {
                            CanvasSize::new(
                                f32::from(shape(window, label, LABEL_FONT, INK).width).ceil() + 4.,
                                18.,
                            )
                        };
                        let host = labels.clone();
                        div()
                            .id(SharedString::from(relation_id(e.id, ctx.item.label_index)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(size.width * z))
                            .h(px(size.height * z))
                            .when(kind == ArgumentFlow, |d| {
                                d.rounded_full().shadow_2xs().bg(rgb(c))
                            })
                            .text_size(px(LABEL_FONT * z))
                            .line_height(px(LABEL_FONT * z))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if kind == ArgumentFlow { 0xffffff } else { c }))
                            .opacity(if ctx.item.emphasis == NodeEmphasis::Dimmed {
                                0.28
                            } else {
                                1.
                            })
                            .child(label.to_owned())
                            .cursor_pointer()
                            .hover(move |s| s.underline())
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = host.update(cx, |this, cx| {
                                    this.canvas.update(cx, |canvas, cx| {
                                        canvas.select_nodes([a, b], cx);
                                    });
                                });
                            })
                            .into_any_element()
                    },
                ));
            if kind == ExtractionTree {
                let view = cx.weak_entity();
                canvas = canvas.with_node_hover_chrome_renderer(node_hover_chrome_renderer(
                    move |_, ctx, _, cx| {
                        let item = &ctx.item;
                        let visible = if item.has_branch_children && !item.collapsed {
                            view.upgrade().map(|canvas| {
                                let engine = canvas.read(cx).engine();
                                let view = engine.view();
                                view.descendants(item.id)
                                    .into_iter()
                                    .filter(|&id| view.is_node_effectively_visible(id))
                                    .count()
                            })
                        } else {
                            None
                        };
                        branch_tip(item, visible)
                    },
                ));
            }
            if !derived_routes.is_empty() {
                canvas.set_derived_edge_routes(derived_routes, cx);
            }
            if initial_extra_bounds.is_some() {
                canvas.set_extra_content_bounds(initial_extra_bounds, cx);
            }
            if let Some(id) = graph::cluster_c(store.read(cx).graph()) {
                canvas.set_container_hull(id, Some(jellyflow::HullOptions::new(26., 20.)), cx);
            }
            canvas
        });
        if kind == ExtractionTree {
            cx.observe_in(&store, window, |this, _, window, cx| {
                tree::reconcile_editor(this, window, cx);
            })
            .detach();
        }
        cx.subscribe_in(&canvas, window, |this, _, event, window, cx| match event {
            FlowCanvasEvent::Engine(CanvasEvent::NodeAdornmentClicked {
                node,
                slot: FOLD_SLOT,
                ..
            }) if this.kind == ExtractionTree => tree::toggle_fold(this, *node, cx),
            FlowCanvasEvent::ViewportSettled { .. } if this.kind == GenealogyTimeline => {
                cx.notify()
            }
            FlowCanvasEvent::GeometryMeasured if this.kind == ExtractionTree => {
                tree::measured(this, window, cx)
            }
            FlowCanvasEvent::Engine(
                CanvasEvent::EditRequested(id) | CanvasEvent::NodeDoubleClicked { node: id, .. },
            ) if this.kind == ExtractionTree => {
                tree::edit(this, *id, window, cx);
            }
            FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged { selection, .. }) => {
                this.review = selection.nodes.first().copied();
                cx.notify();
            }
            FlowCanvasEvent::Engine(
                CanvasEvent::NodeFoldToggled { .. } | CanvasEvent::FocusRootChanged { .. },
            ) if this.kind == ExtractionTree => tree::reflow(this, cx),
            FlowCanvasEvent::GraphMutated => {
                if let Some(compute) = this.extra_bounds {
                    let bounds = compute(this.store.read(cx).graph());
                    this.canvas.update(cx, |canvas, cx| {
                        canvas.set_extra_content_bounds(bounds, cx);
                    });
                }
                cx.notify();
            }
            FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged { .. }) => cx.notify(),
            _ => {}
        })
        .detach();
        Self {
            kind,
            store,
            canvas,
            legend,
            filters,
            active: 0,
            returns: RevealReturnStack::new(),
            review: None,
            peek: None,
            timeline,
            extra_bounds,
            last_viewport_size: ViewSize::default(),
            editor: None,
            report,
            sizes: Default::default(),
        }
    }
}
