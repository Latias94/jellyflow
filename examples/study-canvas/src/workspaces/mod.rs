//! Independent documents sharing the GPUI adapter. Each example supplies its own
//! topology and world decorations. Canvas state stays out of the payload.
mod argument;
mod graph;
mod matrix;
mod timeline;
mod tree;
use gpui_kit::{
    AppContext as _, Context, Div, Entity, FontFeatures, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, PathBuilder, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextAlign, TextRun, Window, div, fill,
    prelude::FluentBuilder as _, px, rgb, rgba,
};
use jellyflow::{
    AdornmentPlacement, CanvasEvent, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, Edge,
    EdgeLabelPlacement, EdgeMarkerKind, EdgeRoute, EmphasisMode, Graph, GraphStore, Node,
    NodeEmphasis, NodeId, NodeLayer, RevealOptions, ViewEdgeId, ViewPoint, ViewRect, ViewSize,
};
use jellyflow_gpui_kit::{
    CanvasAppearance, CanvasPaintContext, CanvasPaintLayer, EdgeStyle, EdgeStyleTarget, FlowCanvas,
    FlowCanvasEvent, MiniMapPlacement, NodeAdornment, NodeAdornmentContext, NodeRenderContext,
    canvas_layer_painter, edge_label_renderer, edge_style_resolver, node_adornment_renderer,
    node_hover_chrome_renderer, node_renderer,
};
use jellyflow_layout::{LayoutApplyOptions, LayoutRequest, LayoutScratch, layout};
use jellyflow_mindmap::{MindmapPolicy, RevealReturnStack, reveal_node_compacted};
use std::collections::VecDeque;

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
            Clusters => unreachable!("Clusters uses the reader document"),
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
        p.scene.compact_zoom = Some(0.29);
        p.scene.overview_zoom = Some(0.16);
        p.scene.lod_hysteresis = 0.04;
        p.scene.keep_selected_full_lod = true;
        let (top, bottom) = match self {
            ArgumentFlow => (56., 78.),
            GenealogyTimeline => (54., 68.),
            KnowledgeGraph => (14., 54.),
            _ => (0., 0.),
        };
        p.camera.safe_insets = jellyflow::ViewInsets::new(top, 0., bottom, 0.);
        if self == KnowledgeGraph {
            p.scene.parallel_edge_spacing = 46.0;
        }
        p
    }
}
pub(crate) fn tabular() -> FontFeatures {
    FontFeatures(vec![("tnum".into(), 1)].into())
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
        .with_route(EdgeRoute::Bezier { curvature: 0.35 })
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
    filters: Vec<(&'static str, Vec<NodeId>)>,
    legend: &'static str,
    paint: fn(&Document, &mut Painter<'_>),
}
impl Scene {
    fn new(graph: Document, legend: &'static str) -> Self {
        Self {
            graph,
            legend,
            filters: vec![],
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
    store
        .apply_changes(&changes)
        .expect("consistent layout geometry");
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

fn render_card(kind: WorkspaceKind, card: &Card, ctx: &NodeRenderContext) -> Div {
    let z = ctx.zoom;
    let u = |v: f32| px(v * z);
    let (face, c, id) = (card.face, card.color, ctx.item.id);
    let mut base = div()
        .w_full()
        .when(face != Face::Letters, |d| d.h_full())
        .relative()
        .flex()
        .flex_col()
        .rounded(u(11.))
        .text_color(rgb(INK));
    if face == Face::Zone {
        return base;
    }
    if face == Face::Lane {
        return base
            .bg(tint(c, 11))
            .border_1()
            .border_color(tint(c, 46))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(u(40.))
                    .bg(rgb(c))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(u(17.))
                    .line_height(u(17.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0xffffff))
                    .child(card.body.clone()),
            )
            .child(
                div()
                    .ml(u(56.))
                    .when_else(c == TEAL, |d| d.absolute().bottom(u(8.)), |d| d.mt(u(9.)))
                    .text_size(u(14.))
                    .line_height(u(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tint(c, 185))
                    .child(card.title),
            );
    }
    let large = kind == ArgumentFlow;
    if face == Face::Panel {
        return base
            .bg(tint(c, 13))
            .border_1()
            .border_color(tint(c, 56))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(u(14.))
                    .h(u(36.))
                    .bg(rgb(c))
                    .text_size(u(if large { 16. } else { 13. }))
                    .line_height(u(if large { 16. } else { 13. }))
                    .text_color(rgb(0xffffff))
                    .font_weight(FontWeight::BOLD)
                    .child(card.title),
            );
    }
    let halo = matches!(face, Face::Hub | Face::Gold | Face::Breakthrough);
    let year = matches!(face, Face::Milestone | Face::Breakthrough);
    let edge = if face == Face::Gold { 0xd39520 } else { c };
    let glow = |blur, spread, alpha| gpui_kit::BoxShadow {
        inset: false,
        color: tint(edge, alpha),
        offset: gpui_kit::point(px(0.), u(2.)),
        blur_radius: u(blur),
        spread_radius: u(spread),
    };
    base = base
        .opacity(if ctx.emphasis() == NodeEmphasis::Dimmed {
            0.3
        } else {
            1.
        })
        .bg(rgb(if face == Face::Gold {
            0xfffaeb
        } else {
            0xffffff
        }))
        .border(u(if halo { 1.5 } else { 1. }))
        .border_color(tint(edge, if halo { 220 } else { 65 }))
        .shadow_2xs()
        .when(halo, |d| {
            d.shadow(vec![glow(8., 1., 48), glow(24., 3., 42)])
        })
        .when(matches!(face, Face::Gold | Face::Breakthrough), |d| {
            d.child(
                div()
                    .absolute()
                    .inset(u(3.))
                    .rounded(u(8.))
                    .border(u(1.))
                    .border_color(tint(edge, 195)),
            )
        })
        .when(matches!(face, Face::Topic | Face::Claim), |d| {
            d.rounded_full()
                .bg(rgb(0xffffff))
                .border_color(tint(c, 125))
                .child(div().absolute().inset_0().rounded_full().bg(tint(c, 25)))
        })
        .when(ctx.item.selected || ctx.item.hovered, |d| {
            d.border_color(rgb(c)).child(
                div()
                    .absolute()
                    .inset(u(-2.))
                    .when_else(
                        matches!(face, Face::Topic | Face::Claim),
                        |d| d.rounded_full(),
                        |d| d.rounded(u(13.)),
                    )
                    .border_1()
                    .border_color(tint(c, 175)),
            )
        });
    if face == Face::Paper {
        base = base.overflow_hidden().child(matrix::ribbon(c, z));
    }
    if year {
        base = base.child(
            div()
                .flex_none()
                .rounded_t(u(10.))
                .bg(rgb(c))
                .px(u(12.))
                .h(u(27.))
                .flex()
                .items_center()
                .text_color(rgb(0xffffff))
                .font_features(tabular())
                .text_size(u(15.))
                .line_height(u(15.))
                .font_weight(FontWeight::BOLD)
                .child(card.body.clone()),
        );
    }
    let text = |key: &str, value: String| {
        ctx.selectable_text(SharedString::from(format!("{key}-{id}")), value)
    };
    let tags = div()
        .flex()
        .gap(u(4.))
        .children(card.tags.iter().map(|&tag| {
            div()
                .rounded_full()
                .px(u(6.))
                .h(u(19.))
                .flex()
                .items_center()
                .bg(tint(c, 23))
                .text_color(rgb(c))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(u(if large { 12. } else { 11. }))
                .line_height(u(if large { 12. } else { 11. }))
                .child(tag)
        }));
    let mut body = div().flex().flex_col().min_w_0().gap(u(6.));
    if !year && !card.body.is_empty() {
        body = body.child(
            div()
                .text_size(u(if large { 15. } else { 13. }))
                .line_height(u(if large { 19. } else { 17. }))
                .text_color(rgb(MUTED))
                .child(text("body", card.body.clone())),
        );
    }
    if !card.tags.is_empty() {
        body = body.child(tags);
    }
    let title = div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(u(if large {
            18.
        } else if halo || face == Face::Chapter {
            17.
        } else {
            15.
        }))
        .line_height(u(if matches!(face, Face::Topic | Face::Claim) {
            15.
        } else if large {
            22.
        } else {
            19.
        }))
        .text_color(rgb(if halo || face == Face::Topic { c } else { INK }))
        .child(text("title", card.title.to_owned()));
    let mut content = div()
        .w_full()
        .flex()
        .flex_col()
        .justify_center()
        .gap(u(6.))
        .px(u(if year { 9. } else { 14. }))
        .when_else(face == Face::Letters, |d| d.py(u(14.)), |d| d.flex_1());
    if face == Face::Chapter || face == Face::Paper {
        let cover = face == Face::Chapter;
        content = content.child(
            div()
                .flex()
                .items_center()
                .gap(u(9.))
                .child(
                    div()
                        .flex_none()
                        .w(u(if cover { 32. } else { 21. }))
                        .h(u(if cover { 40. } else { 26. }))
                        .rounded(u(3.))
                        .bg(rgb(c))
                        .border_l(u(3.))
                        .border_color(tint(INK, 95))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(u(3.))
                        .when_else(
                            cover,
                            |d| d.text_size(u(15.)).text_color(rgb(0xffffff)).child("04"),
                            |d| {
                                d.children(
                                    [10., 10., 6.]
                                        .map(|w| div().w(u(w)).h(u(1.5)).bg(rgb(0xffffff))),
                                )
                            },
                        ),
                )
                .text_size(u(12.))
                .line_height(u(12.))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(c))
                .child(if cover {
                    "COGNITIVE SCIENCE"
                } else {
                    "SOURCE PAPER"
                }),
        );
    }
    content = content.child(title);
    if face == Face::Letters {
        content = content.child(
            div()
                .flex()
                .gap(u(10.))
                .items_center()
                .child(body.flex_1())
                .child(tree::letter_grid(z).flex_none()),
        );
    } else if (!year && !card.body.is_empty()) || !card.tags.is_empty() {
        content = content.child(body);
    }
    base.child(content)
}

pub(crate) fn zoom_symbol(plus: bool, ink: Hsla) -> Div {
    div()
        .relative()
        .size(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .child(div().w_full().h(px(1.8)).rounded_full().bg(ink))
        .when(plus, |d| {
            d.child(div().absolute().w(px(1.8)).h_full().rounded_full().bg(ink))
        })
}

pub(crate) fn branch_tip(item: &jellyflow::NodeLayoutItem, visible: Option<usize>) -> Div {
    if !item.has_branch_children && !item.collapsed {
        return div();
    }
    let text = if item.collapsed {
        format!(
            "Expand branch · +{} hidden",
            item.collapsed_descendant_count.max(1)
        )
    } else if let Some(count) = visible {
        format!(
            "Collapse branch · {count} {}",
            if count == 1 { "item" } else { "items" }
        )
    } else {
        "Collapse branch".into()
    };
    div()
        .flex()
        .items_center()
        .h(px(30.))
        .px(px(11.))
        .rounded(px(8.))
        .bg(rgb(0x213a37))
        .shadow_sm()
        .text_color(rgb(0xffffff))
        .text_size(px(12.))
        .line_height(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(text)
}

fn star(zoom: f32) -> impl IntoElement {
    gpui_kit::canvas(
        |_, _, _| (),
        |b, _, window, _| {
            let mut path = PathBuilder::fill();
            let radius = b.size.width * 0.5;
            let center = b.center();
            for i in 0..10 {
                let angle = i as f32 * std::f32::consts::PI / 5.;
                let r = if i % 2 == 0 { radius } else { radius * 0.46 };
                let point = gpui_kit::point(center.x + r * angle.sin(), center.y - r * angle.cos());
                if i == 0 {
                    path.move_to(point);
                } else {
                    path.line_to(point);
                }
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(0x74450a));
            }
        },
    )
    .size(px(21. * zoom))
}

const FOLD_SLOT: u32 = 1;
fn render_adornments(
    kind: WorkspaceKind,
    hovered: bool,
    card: &Card,
    item: &jellyflow::NodeLayoutItem,
    zoom: f32,
    hull_top_right: Option<ViewPoint>,
) -> Vec<NodeAdornment> {
    let c = card.color;
    let u = |n: f32| px(n * zoom);
    let badge = div()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .font_weight(FontWeight::BOLD)
        .shadow_xs();
    let (placement, layer, interactive, element) = if kind == ExtractionTree
        && (item.has_branch_children || item.collapsed)
    {
        if !item.accepts_canonical_measurement() {
            return Vec::new();
        }
        (
            AdornmentPlacement::right_center(),
            NodeLayer::Foreground,
            true,
            badge
                .relative()
                .border_1()
                .cursor_pointer()
                .when(hovered, |d| {
                    d.shadow(vec![gpui_kit::BoxShadow {
                        inset: false,
                        color: tint(c, 48),
                        offset: gpui_kit::point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(3.),
                    }])
                })
                .when_else(
                    item.collapsed,
                    |d| {
                        d.min_w(px(26.))
                            .h(px(26.))
                            .px(px(6.))
                            .bg(rgb(c))
                            .border_color(rgb(if hovered { 0xffffff } else { c }))
                            .text_color(rgb(0xffffff))
                            .line_height(px(12.))
                            .text_size(px(12.))
                            .child(format!("+{}", item.collapsed_descendant_count.max(1)))
                    },
                    |d| {
                        d.size(px(26.))
                            .bg(rgb(0xffffff))
                            .border_color(tint(c, if hovered { 255 } else { 155 }))
                            .when(hovered, |d| {
                                d.child(div().absolute().inset_0().rounded_full().bg(tint(c, 28)))
                            })
                            .child(div().w(px(9.)).h(px(1.8)).rounded_full().bg(rgb(c)))
                    },
                ),
        )
    } else if card.face == Face::Zone {
        let placement = hull_top_right.map_or_else(
            || AdornmentPlacement::side((0.86, 0.), (0.5, 0.5)),
            |point| {
                let origin = item.screen_top_left;
                AdornmentPlacement::side((0., 0.), (0.5, 0.5))
                    .with_offset_px(ViewPoint::new(point.x - origin.x, point.y - origin.y))
            },
        );
        (
            placement,
            NodeLayer::Backdrop,
            false,
            badge
                .px(u(15.))
                .h(u(30.))
                .bg(rgb(c))
                .text_color(rgb(0xffffff))
                .text_size(u(14.))
                .line_height(u(14.))
                .child(card.title),
        )
    } else if card.face == Face::Breakthrough {
        (
            AdornmentPlacement::top_right(),
            NodeLayer::Foreground,
            false,
            badge
                .size(u(32.))
                .bg(rgb(0xffcf50))
                .border_2()
                .border_color(rgb(0xffffff))
                .child(star(zoom)),
        )
    } else {
        return vec![];
    };
    vec![NodeAdornment {
        slot: FOLD_SLOT,
        placement,
        layer,
        interactive,
        element: element.into_any_element(),
    }]
}

pub(crate) fn escape_focus_or_selection<S: jellyflow::GraphCommandTarget + 'static>(
    canvas: &Entity<FlowCanvas<S>>,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> bool {
    canvas.update(cx, |canvas, cx| {
        let focused = canvas.engine().view().focus_root().is_some();
        if focused {
            canvas.set_focus_root(None, false, window, cx);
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

/// Keep the revealed card in place when a workspace uses measured or DAG
/// positions instead of the default expanded positions.
pub(crate) fn reveal_with_layout<S: jellyflow::GraphSource>(
    source: &S,
    engine: &mut jellyflow::CanvasEngine,
    policy: &MindmapPolicy,
    node: NodeId,
    options: RevealOptions,
    layout: impl FnOnce(&mut jellyflow::CanvasEngine),
) -> Option<jellyflow::RevealRestore> {
    let (plan, _) = reveal_node_compacted(
        source,
        engine,
        policy,
        &mut LayoutScratch::default(),
        node,
        options.with_restore_selection(true),
        None,
    )
    .ok()??;
    if !plan.unfolded_ancestors.is_empty() || plan.exit_focus_root {
        let before = engine.view().view_resting_pos(node);
        layout(engine);
        if let (Some(before), Some(after)) = (before, engine.view().view_resting_pos(node)) {
            engine.compensate_world_shift(after - before);
        }
    }
    Some(plan.restore)
}

/// Pair each core return point with the reader or sidebar state it belongs to.
#[derive(Default)]
pub(crate) struct RevealHistory<T> {
    stack: RevealReturnStack,
    sidebar: VecDeque<T>,
}

impl<T> RevealHistory<T> {
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    pub fn sidebar_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.sidebar.iter_mut()
    }

    pub fn push(&mut self, restore: jellyflow::RevealRestore, state: T) {
        self.stack.push(restore);
        self.sidebar.push_back(state);
        self.sidebar.drain(..self.sidebar.len() - self.stack.len());
    }

    pub fn restore<S: jellyflow::GraphSource>(
        &mut self,
        source: &S,
        engine: &mut jellyflow::CanvasEngine,
        policy: &MindmapPolicy,
    ) -> Option<T> {
        match self.stack.pop_and_restore(
            source,
            engine,
            policy,
            &mut LayoutScratch::default(),
            None,
        ) {
            Ok(Some(_)) => self.sidebar.pop_back(),
            Ok(None) => {
                self.sidebar.clear();
                None
            }
            Err(_) => None,
        }
    }
}

pub(crate) struct Research {
    kind: WorkspaceKind,
    store: Entity<Store>,
    canvas: Entity<FlowCanvas<Store>>,
    filters: Vec<(&'static str, Vec<NodeId>)>,
    active: usize,
    legend: &'static str,
    returns: RevealHistory<Option<NodeId>>,
    review: Option<NodeId>,
    editor: Option<tree::Editor>,
    report: Option<NodeId>,
    last_viewport_size: ViewSize,
    sizes: std::collections::BTreeMap<NodeId, CanvasSize>,
}
impl Research {
    pub fn new(kind: WorkspaceKind, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Scene {
            graph,
            filters,
            legend,
            paint,
        } = kind.build(|text| label_size(window, text));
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
        let labels = cx.weak_entity();
        let canvas = cx.new(|cx| {
            let mut appearance = CanvasAppearance::default();
            appearance.minimap = MiniMapPlacement::Hidden;
            appearance.theme.background = rgb(match kind {
                ExtractionTree | SynthesisMatrix => 0xf9f8f4,
                ArgumentFlow => 0xfbf9f2,
                _ => 0xf8fafd,
            })
            .into();
            appearance.theme.grid = tint(MUTED, 50);
            appearance.theme.grid_major = tint(MUTED, 68);
            appearance.grid_spacing = 22.;
            let renderer = node_renderer(move |store: &Entity<Store>, ctx, _, cx| {
                store
                    .read(cx)
                    .graph()
                    .nodes
                    .get(&ctx.item.id)
                    .map_or_else(div, |n| render_card(kind, &n.data, ctx))
            });
            let mut canvas = FlowCanvas::new(kind.slug(), store.clone(), renderer, cx)
                .with_profile(kind.profile())
                .with_node_adornment_renderer(node_adornment_renderer(
                    move |store: &Entity<Store>, ctx: &NodeAdornmentContext, _, cx| {
                        render_adornments(
                            kind,
                            ctx.is_slot_hovered(FOLD_SLOT),
                            &store.read(cx).graph().nodes[&ctx.item.id].data,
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
                        let EdgeStyleTarget::Edge {
                            view_edge,
                            source,
                            target,
                            ..
                        } = *target
                        else {
                            return EdgeStyle::default();
                        };
                        let a = graph.nodes[&source].data.color;
                        let b = graph.nodes[&target].data.color;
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
                        let e = &store.read(cx).graph().edges[&ctx.item.edge];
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
            }) if this.kind == ExtractionTree => this
                .canvas
                .update(cx, |canvas, cx| canvas.toggle_collapse(*node, window, cx)),
            FlowCanvasEvent::ViewportSettled { .. } if this.kind == GenealogyTimeline => {
                cx.notify()
            }
            FlowCanvasEvent::GeometryMeasured if this.kind == ExtractionTree => {
                tree::measured(this, window, cx)
            }
            FlowCanvasEvent::Engine(
                CanvasEvent::EditRequested(id) | CanvasEvent::NodeDoubleClicked { node: id, .. },
            ) if this.kind == ExtractionTree => tree::edit(this, *id, window, cx),
            FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged { selection, .. }) => {
                this.review = selection.nodes.first().copied();
                cx.notify();
            }
            FlowCanvasEvent::Engine(CanvasEvent::NodeFoldToggled { .. })
                if this.kind == ExtractionTree =>
            {
                tree::reflow(this, cx);
                cx.notify();
            }
            FlowCanvasEvent::GraphMutated => cx.notify(),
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
            returns: RevealHistory::default(),
            review: None,
            last_viewport_size: ViewSize::default(),
            editor: None,
            report,
            sizes: Default::default(),
        }
    }
    fn sync_hud(&mut self, cx: &mut Context<Self>) {
        let size = self.canvas.read(cx).viewport_size();
        if size == self.last_viewport_size {
            return;
        }
        self.last_viewport_size = size;
        cx.notify();
        self.canvas.update(cx, |canvas, cx| {
            let panel = |x: f32, w, h| {
                ViewRect::new(
                    ViewPoint::new(x, size.height - h - 14.),
                    ViewSize::new(w, h),
                )
            };
            let rects = match self.kind {
                ArgumentFlow => argument::panels(size),
                GenealogyTimeline => vec![panel(
                    (size.width - timeline::WIDTH) / 2.,
                    timeline::WIDTH,
                    48.,
                )],
                KnowledgeGraph => vec![panel((size.width - 450.) / 2., 450., 40.)],
                _ => vec![],
            };
            canvas.set_occluders(rects, cx);
        });
    }
    fn fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_hud(cx);
        self.canvas.update(cx, |canvas, cx| {
            canvas.fit_view(
                if self.kind == ArgumentFlow { 16. } else { 24. },
                None,
                window,
                cx,
            );
        });
        cx.notify();
    }
    fn reveal(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let restore = self.canvas.update(cx, |canvas, cx| {
            canvas.sync_now(cx);
            let store = self.store.read(cx);
            reveal_with_layout(
                store,
                &mut canvas.engine_mut(),
                &tree::policy(),
                id,
                RevealOptions::default(),
                |engine| tree::layout_expanded(store, engine),
            )
        });
        if let Some(restore) = restore {
            self.returns.push(restore, self.review);
            self.review = Some(id);
            cx.notify();
        }
    }
    pub fn shortcut(
        &mut self,
        key: &gpui_kit::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use gpui_kit::Focusable as _;
        let focused = self
            .editor
            .as_ref()
            .map(|editor| editor.input.read(cx))
            .filter(|input| input.focus_handle(cx).is_focused(window));
        if focused.is_some_and(|input| input.is_composing()) {
            return false;
        }
        let editor_focused = focused.is_some();
        if self.kind == GenealogyTimeline && timeline::step(self, key, window, cx) {
            return true;
        }
        if key.key == "escape" {
            match escape_target(
                self.canvas.read(cx).has_active_gesture(),
                cx.has_active_drag(),
                || {
                    self.canvas
                        .update(cx, |c, cx| c.has_text_selection(window, cx))
                },
                editor_focused,
            ) {
                EscapeTarget::Canvas => return false,
                EscapeTarget::Sidebar => {
                    tree::escape(self, window, cx);
                    return true;
                }
                EscapeTarget::Workspace => {}
            }
        }
        if editor_focused {
            if key.key == "enter" && (key.modifiers.control || key.modifiers.platform) {
                tree::save_draft(self, false, window, cx);
                return true;
            }
            return false;
        }
        if self.kind == ExtractionTree
            && key.key == "f2"
            && let Some(id) = tree::edit_target(
                self.store.read(cx).graph(),
                &self.canvas.read(cx).selection(),
                self.review,
                self.report,
            )
        {
            tree::edit(self, id, window, cx);
            return true;
        }
        if key.key != "escape" {
            return false;
        }
        let previous = self.canvas.update(cx, |canvas, cx| {
            canvas.sync_now(cx);
            let store = self.store.read(cx);
            let mut engine = canvas.engine_mut();
            let previous = self.returns.restore(store, &mut engine, &tree::policy())?;
            tree::layout_expanded(store, &mut engine);
            Some(previous.filter(|id| store.graph().nodes.contains_key(id)))
        });
        let Some(previous) = previous else {
            if self.active != 0 {
                self.filter(0, cx);
                return true;
            }
            return escape_focus_or_selection(&self.canvas, window, cx);
        };
        self.review = previous;
        cx.notify();
        true
    }
    fn filter(&mut self, index: usize, cx: &mut Context<Self>) {
        self.active = index;
        let mode = if index == 0 {
            EmphasisMode::None
        } else {
            EmphasisMode::custom_nodes(self.filters[index].1.iter().copied())
        };
        self.canvas
            .update(cx, |canvas, cx| canvas.set_emphasis_mode(mode, cx));
        cx.notify();
    }
}
fn button(label: &'static str, active: bool) -> gpui_kit::Stateful<Div> {
    pill(label, active).child(label)
}
fn zoom_button(plus: bool) -> gpui_kit::Stateful<Div> {
    pill(if plus { "zoom-in" } else { "zoom-out" }, false)
        .child(zoom_symbol(plus, rgb(MUTED).into()))
}
fn pill(id: &'static str, active: bool) -> gpui_kit::Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(13.))
        .h(px(30.))
        .flex()
        .items_center()
        .rounded_full()
        .text_size(px(12.))
        .line_height(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .text_color(rgb(if active { 0xffffff } else { MUTED }))
        .bg(rgb(if active { INK } else { 0xffffff }))
        .hover(move |s| s.bg(rgb(if active { BLUE } else { 0xeef2fa })))
        .active(|s| s.bg(rgb(0xc1d4ed)))
}
impl Render for Research {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let host = cx.weak_entity();
        let last_size = self.last_viewport_size;
        let zoom = self.canvas.read(cx).viewport().zoom;
        div()
            .size_full()
            .flex()
            .bg(rgb(0xffffff))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .overflow_hidden()
                            .child(self.canvas.clone())
                            .on_children_prepainted(move |children, window, _| {
                                let Some(bounds) = children.first() else {
                                    return;
                                };
                                let size = ViewSize::new(
                                    bounds.size.width.into(),
                                    bounds.size.height.into(),
                                );
                                if size.is_positive_finite() && size != last_size {
                                    let host = host.clone();
                                    window.on_next_frame(move |window, cx| {
                                        let _ = host.update(cx, |this, cx| {
                                            if this.last_viewport_size.is_positive_finite() {
                                                this.sync_hud(cx);
                                            } else {
                                                this.fit(window, cx);
                                            }
                                        });
                                    });
                                }
                            })
                            .when(self.kind == ArgumentFlow, |d| {
                                d.children(argument::hud(self.last_viewport_size))
                            })
                            .when(self.kind == GenealogyTimeline, |d| {
                                d.child(timeline::scrubber(self, cx))
                            })
                            .when(self.kind == KnowledgeGraph, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .bottom(px(14.))
                                        .w_full()
                                        .flex()
                                        .justify_center()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .occlude()
                                                .gap(px(3.))
                                                .rounded_full()
                                                .bg(rgb(0xffffff))
                                                .p(px(4.))
                                                .shadow_sm()
                                                .border_1()
                                                .border_color(tint(INK, 25))
                                                .child(
                                                    div()
                                                        .pl(px(12.))
                                                        .pr(px(6.))
                                                        .text_size(px(12.))
                                                        .line_height(px(12.))
                                                        .text_color(rgb(MUTED))
                                                        .child("Filter"),
                                                )
                                                .children(self.filters.iter().enumerate().map(
                                                    |(i, (name, _))| {
                                                        button(name, self.active == i).on_click(
                                                            cx.listener(move |this, _, _, cx| {
                                                                this.filter(i, cx)
                                                            }),
                                                        )
                                                    },
                                                )),
                                        ),
                                )
                            }),
                    )
                    .child(
                        div()
                            .h(px(42.))
                            .flex_none()
                            .border_t_1()
                            .border_color(tint(INK, 26))
                            .px(px(16.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .line_height(px(12.))
                            .text_color(rgb(MUTED))
                            .child(div().flex_1().min_w_0().truncate().child(self.legend))
                            .when(self.kind == GenealogyTimeline, |d| {
                                d.children(self.filters.iter().enumerate().map(|(i, (name, _))| {
                                    button(name, self.active == i).on_click(
                                        cx.listener(move |this, _, _, cx| this.filter(i, cx)),
                                    )
                                }))
                            })
                            .child(zoom_button(false).on_click(cx.listener(|this, _, w, cx| {
                                this.canvas.update(cx, |c, cx| c.zoom_by(0.8, None, w, cx))
                            })))
                            .child(
                                div()
                                    .w(px(48.))
                                    .text_center()
                                    .font_features(tabular())
                                    .child(format!("{:.0}%", 100. * zoom)),
                            )
                            .child(zoom_button(true).on_click(cx.listener(|this, _, w, cx| {
                                this.canvas.update(cx, |c, cx| c.zoom_by(1.25, None, w, cx))
                            })))
                            .child(
                                button("Fit view", false)
                                    .on_click(cx.listener(|this, _, w, cx| this.fit(w, cx))),
                            ),
                    ),
            )
            .when(self.kind == ExtractionTree, |el| {
                el.child(tree::outline(self, cx))
            })
    }
}
#[cfg(test)]
pub(crate) fn assert_drag_before_return(
    store: &mut impl jellyflow::GraphCommandTarget,
    profile: CanvasProfile,
    node: NodeId,
    mut sidebar_open: bool,
) {
    use jellyflow::{
        CanvasEngine, CanvasInput, InputContext, KeySample, LogicalKey, PointerButton,
        PointerSample, RevealTarget, ViewPoint, ViewSize,
    };
    let size = ViewSize::new(540., 420.);
    let mut engine = CanvasEngine::new(profile);
    engine.sync(store);
    let before = engine.viewport();
    let revisions = store.revisions();
    let pos = store.node(node).unwrap().pos;
    let plan = engine
        .plan_reveal(
            store,
            RevealTarget::Node(node),
            size,
            RevealOptions::default(),
        )
        .unwrap();
    engine.apply_reveal(store, &plan, None);
    let mut stops = RevealReturnStack::default();
    stops.push(plan.restore);
    assert_ne!(engine.viewport(), before);
    let frame = engine.begin_frame(store, size);
    engine.finish_frame(store, frame, []);
    let center = engine
        .view()
        .node_rect(store, node)
        .unwrap()
        .center()
        .unwrap();
    let start = engine.viewport().screen_point_for_canvas(center).unwrap();
    let sample = |offset, time| {
        PointerSample::new(
            ViewPoint::new(start.x - offset, start.y),
            PointerButton::Left,
            Default::default(),
            size,
            time,
            1,
        )
    };
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    engine.dispatch(store, CanvasInput::PointerDown(sample(0., 0.)), context);
    engine.dispatch(store, CanvasInput::PointerMove(sample(52., 0.1)), context);
    assert!(engine.has_active_gesture());
    assert!(engine.presentation(store).dragging_nodes.contains(&node));
    let editor_open = sidebar_open;
    let mut escape = |engine: &CanvasEngine| match escape_target(
        engine.has_active_gesture(),
        false,
        || false,
        sidebar_open,
    ) {
        EscapeTarget::Canvas => false,
        EscapeTarget::Sidebar => {
            sidebar_open = false;
            false
        }
        EscapeTarget::Workspace => true,
    };
    assert!(!escape(&engine));
    assert_eq!(stops.len(), 1);
    engine.dispatch(
        store,
        CanvasInput::Key(KeySample::new(LogicalKey::Escape, Default::default())),
        context,
    );
    assert!(!engine.has_active_gesture());
    let up = engine.dispatch(store, CanvasInput::PointerUp(sample(52., 0.2)), context);
    assert!(up.apply_outcome.is_none());
    assert_eq!(store.node(node).unwrap().pos, pos);
    assert_eq!(store.revisions(), revisions);
    if editor_open {
        // The drag consumed the first Escape. Only the next one closes the sidebar.
        assert!(!escape(&engine));
        assert_eq!(stops.len(), 1);
    }
    assert!(escape(&engine));
    stops
        .pop_and_restore(
            store,
            &mut engine,
            &tree::policy(),
            &mut LayoutScratch::default(),
            None,
        )
        .unwrap()
        .unwrap();
    assert!(stops.is_empty());
    assert_eq!(engine.viewport(), before);
}

#[cfg(test)]
mod tests {
    use super::*;
    // Deterministic metrics keep layout tests independent of the installed system font.
    fn measure(s: &str) -> CanvasSize {
        CanvasSize::new(s.len() as f32 * 7.5 + 24., 26.)
    }
    fn overlaps(a: CanvasRect, b: CanvasRect) -> bool {
        a.left() < b.right() && a.right() > b.left() && a.top() < b.bottom() && a.bottom() > b.top()
    }
    #[test]
    fn reference_graphs_validate_and_fit_at_full_lod() {
        for kind in WorkspaceKind::all().into_iter().skip(1) {
            assert_eq!(
                kind.profile().text,
                jellyflow::TextDragPolicy::SelectWhenSelected
            );
            let scene = kind.build(measure);
            let g = scene.graph;
            assert!(g.validate().is_ok(), "{kind:?} {:?}", g.validate());
            let mut engine = jellyflow::CanvasEngine::new(kind.profile());
            assert!(engine.fit_view(&g, jellyflow::ViewSize::new(1228., 720.), 36., None));
            assert!(
                engine.viewport().zoom > kind.profile().scene.compact_zoom.unwrap() + 0.04,
                "{kind:?}"
            );
            assert!(!engine.needs_tick());
            for a in g.nodes.values().filter(|n| !n.is_container) {
                for b in g.nodes.values().filter(|n| !n.is_container && n.id > a.id) {
                    assert!(
                        !overlaps(bounds(a), bounds(b)),
                        "{} overlaps {}",
                        a.data.title,
                        b.data.title
                    );
                }
            }
        }
    }
    #[test]
    fn routed_labels_clear_cards_and_each_other_at_initial_fit() {
        for kind in [KnowledgeGraph, ArgumentFlow, GenealogyTimeline] {
            let graph = kind.build(measure).graph;
            let screen = jellyflow::ViewSize::new(1480., 780.);
            let mut engine = jellyflow::CanvasEngine::new(kind.profile());
            engine.fit_view(&graph, screen, 36., None);
            let mount = engine.begin_frame(&graph, screen);
            let frame = engine.finish_frame(&graph, mount, []);
            assert_eq!(frame.lod, jellyflow::NodeLod::Full);
            let mut pills = vec![];
            for item in &frame.edge_labels {
                let Some(label) = &graph.edges[&item.edge].label else {
                    continue;
                };
                let s = measure(label);
                let center = item.canvas_pos;
                let pill = rect(
                    center.x - s.width / 2.,
                    center.y - s.height / 2.,
                    s.width,
                    s.height,
                );
                for card in graph.nodes.values().filter(|n| !n.is_container) {
                    assert!(
                        !overlaps(bounds(card), pill),
                        "{label} obscures {}",
                        card.data.title
                    );
                }
                for &(other, prev) in &pills {
                    assert!(!overlaps(pill, prev), "{label} overlaps {other}");
                }
                pills.push((label, pill));
            }
            assert_eq!(
                pills.len(),
                graph.edges.values().filter(|e| e.label.is_some()).count()
            );
        }
    }

    #[test]
    fn research_escape_cancels_drag_before_sidebar_and_reveal() {
        let graph = tree::build().graph;
        let leaf = graph
            .nodes
            .values()
            .find(|n| n.data.face == Face::Letters)
            .unwrap()
            .id;
        let mut store = Store::new(graph);
        assert_drag_before_return(&mut store, ExtractionTree.profile(), leaf, true);
        assert!(!store.can_undo());
    }

    #[test]
    fn revealing_a_folded_leaf_and_returning_preserves_zoom_selection_and_history() {
        let graph = tree::build().graph;
        let leaf = graph
            .nodes
            .values()
            .find(|n| n.data.face == Face::Letters)
            .unwrap()
            .id;
        let branch = graph.nodes[&leaf].branch_parent.unwrap();
        let mut engine = jellyflow::CanvasEngine::new(ExtractionTree.profile());
        let store = Store::new(graph);
        let size = ViewSize::new(480., 400.);
        let frame = engine.begin_frame(&store, size);
        engine.finish_frame(
            &store,
            frame,
            [NodeMeasurement::new(
                leaf,
                CanvasSize::new(340., 260.),
                PortMeasurement::Unreported,
            )],
        );
        engine.set_view_collapsed(&store, branch, Some(true));
        engine.select_node(&store, Some(branch));
        let before = engine.viewport();
        let restore = reveal_with_layout(
            &store,
            &mut engine,
            &tree::policy(),
            leaf,
            RevealOptions::default(),
            |engine| tree::layout_expanded(&store, engine),
        )
        .unwrap();
        let mut history = RevealHistory::default();
        history.push(restore, Some(branch));
        let safe = engine
            .safe_viewport_rect(size)
            .to_canvas_rect(engine.viewport())
            .unwrap();
        assert!(safe.contains_rect(engine.view().node_rect(&store, leaf).unwrap()));
        assert!(!engine.view().is_collapsed(branch));
        assert_eq!(engine.viewport().zoom, before.zoom);
        assert!(engine.view().selection().nodes.contains(&branch));
        engine.select_node(&store, Some(leaf));
        assert_eq!(
            history.restore(&store, &mut engine, &tree::policy()),
            Some(Some(branch))
        );
        assert!(engine.view().selection().nodes.contains(&branch));
        assert_eq!(engine.viewport(), before);
        assert!(engine.view().is_collapsed(branch));
        assert!(!store.can_undo());
        assert!(!engine.needs_tick());
    }

    #[test]
    fn shoal_persists_solved_pill_centers_clear_of_cards_and_other_pills() {
        let g = argument::build(measure).graph;
        let mut placed = vec![];
        assert_eq!(g.nodes.values().filter(|n| n.is_container).count(), 2);
        for edge in g.edges.values() {
            let label = edge.label.as_deref().unwrap();
            let s = measure(label);
            let EdgeLabelPlacement::CanvasPoint(pos) = edge.label_placement else {
                panic!("missing center for {label}")
            };
            let r = rect(
                pos.x - s.width / 2.,
                pos.y - s.height / 2.,
                s.width,
                s.height,
            );
            assert!(
                g.nodes
                    .values()
                    .filter(|n| !n.is_container)
                    .all(|n| !overlaps(bounds(n), r)),
                "{label} intersects card"
            );
            assert!(
                placed.iter().all(|&prev| !overlaps(prev, r)),
                "{label} intersects label"
            );
            placed.push(r);
        }
        assert_eq!(placed.len(), 9);
    }
    #[test]
    fn parallel_claims_are_distinct_bidirectional_arcs() {
        let g = graph::build().graph;
        let link = |s: &str| {
            g.edges
                .values()
                .find(|e| e.label.as_deref() == Some(s))
                .unwrap()
        };
        let (a, b) = (link("contradicts"), link("supports"));
        assert_eq!((a.source, a.target), (b.source, b.target));
        assert_ne!(a.data.color, b.data.color);
        assert!(
            matches!(a.route, EdgeRoute::Arc { .. }) && matches!(b.route, EdgeRoute::Arc { .. })
        );
        let mut engine = jellyflow::CanvasEngine::new(KnowledgeGraph.profile());
        for screen in [ViewSize::new(920., 620.), ViewSize::new(1840., 1240.)] {
            engine.fit_view(&g, screen, 24., None);
            let mount = engine.begin_frame(&g, screen);
            let frame = engine.finish_frame(&g, mount, []);
            let midpoint = |id| {
                frame
                    .edge_plan
                    .resting_edges
                    .iter()
                    .find(|e| e.authored_edge() == Some(id))
                    .unwrap()
                    .path
                    .path(engine.view())
                    .unwrap()
                    .sample(jellyflow::EdgePathAnchor::Center)
                    .unwrap()
                    .point
            };
            assert!((midpoint(a.id) - midpoint(b.id)).length() >= 46.);
        }
        assert_eq!(
            jellyflow::CanvasEngine::new(KnowledgeGraph.profile())
                .view()
                .parallel_edge_spacing(),
            46.
        );
        assert!(
            g.edges
                .values()
                .all(|e| e.source_marker == EdgeMarkerKind::ArrowClosed
                    && e.target_marker == EdgeMarkerKind::ArrowClosed)
        );
    }
    #[test]
    fn citation_labels_follow_cross_lane_arcs() {
        let g = timeline::build().graph;
        let mut engine = CanvasEngine::new(GenealogyTimeline.profile());
        engine.fit_view(&g, SCREEN, 24., None);
        let mount = engine.begin_frame(&g, SCREEN);
        let frame = engine.finish_frame(&g, mount, []);
        for item in &frame.edge_plan.resting_edges {
            let path = item.path.path(engine.view()).unwrap();
            for step in 1..64 {
                let point = path
                    .sample(jellyflow::EdgePathAnchor::Progress(step as f32 / 64.))
                    .unwrap()
                    .point;
                for card in g
                    .nodes
                    .values()
                    .filter(|n| !n.is_container && n.id != item.source && n.id != item.target)
                {
                    assert!(
                        !bounds(card).contains_point(point),
                        "citation crosses {}",
                        card.data.title
                    );
                }
            }
        }
        let mut labels = 0;
        for edge in g.edges.values().filter(|e| e.label.is_some()) {
            assert_ne!(
                g.nodes[&edge.source].container,
                g.nodes[&edge.target].container
            );
            assert!(
                matches!(edge.label_placement,EdgeLabelPlacement::AlongPath{progress,normal_offset,..} if (0.1..0.9).contains(&progress)&&normal_offset!=0.)
            );
            assert!(matches!(edge.route, EdgeRoute::Arc { .. }));
            labels += 1;
        }
        assert!(labels >= 4);
    }

    use jellyflow::{
        CanvasEngine, CanvasInput, InputContext, NodeMeasurement, PointerButton, PointerSample,
        PortMeasurement,
    };
    const SCREEN: ViewSize = ViewSize::new(1480., 816.);
    fn pointer(at: ViewPoint, time: f64) -> PointerSample {
        PointerSample::new(at, PointerButton::Left, Default::default(), SCREEN, time, 1)
    }
    #[test]
    fn exterior_plus_click_preserves_canonical_size_and_position() {
        let mut store = Store::new(tree::build().graph);
        let parent = store
            .graph()
            .nodes
            .values()
            .find(|n| n.data.face == Face::Topic)
            .unwrap();
        let (id, pos, size) = (parent.id, parent.pos, bounds(parent).size);
        let mut engine = CanvasEngine::new(ExtractionTree.profile());
        engine.set_view_collapsed(&store, id, Some(true));
        engine.fit_view(&store, SCREEN, 24., None);
        let mount = engine.begin_frame(&store, SCREEN);
        let mut frame = engine.finish_frame(
            &store,
            mount,
            [NodeMeasurement::new(id, size, PortMeasurement::Unreported)],
        );
        let item = frame
            .foreground_nodes
            .iter()
            .find(|item| item.id == id)
            .unwrap();
        assert!(item.collapsed);
        for lod in [jellyflow::NodeLod::Compact, jellyflow::NodeLod::Overview] {
            let mut preview = *item;
            preview.lod = lod;
            assert!(
                render_adornments(
                    ExtractionTree,
                    false,
                    &parent.data,
                    &preview,
                    frame.viewport.zoom,
                    None
                )
                .is_empty()
            );
        }
        let mut moving = *item;
        moving.moving = true;
        assert!(
            render_adornments(
                ExtractionTree,
                false,
                &parent.data,
                &moving,
                frame.viewport.zoom,
                None
            )
            .is_empty()
        );
        for kind in [
            KnowledgeGraph,
            ArgumentFlow,
            SynthesisMatrix,
            GenealogyTimeline,
        ] {
            assert!(!kind.profile().bindings.branch_shortcuts);
            assert!(
                render_adornments(kind, false, &parent.data, item, frame.viewport.zoom, None)
                    .is_empty()
            );
        }
        let badges = render_adornments(
            ExtractionTree,
            true,
            &store.graph().nodes[&id].data,
            item,
            frame.viewport.zoom,
            None,
        );
        let [badge] = badges.as_slice() else {
            panic!("expected one fold control")
        };
        assert!(badge.interactive && badge.layer == NodeLayer::Foreground);
        assert_eq!(badge.placement, AdornmentPlacement::right_center());
        let badge_size = ViewSize::new(26., 26.);
        let origin = badge
            .placement
            .resolve_top_left(item.screen_rect(), badge_size);
        let at = ViewPoint::new(origin.x + 20., origin.y + 13.);
        assert!(!item.screen_rect().contains_point(at));
        let mut hits = jellyflow::FrameHits::default();
        hits.push_adornment(id, badge.slot, ViewRect::new(origin, badge_size));
        assert!(engine.publish_frame_hits(&mut frame, hits));
        let before = engine.view().measured_node_sizes();
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(at, 0.)),
            InputContext::default(),
        );
        assert!(engine.presentation(&store).dragging_nodes.is_empty());
        let result = engine.dispatch(
            &mut store,
            CanvasInput::PointerUp(pointer(at, 0.1)),
            InputContext::default(),
        );
        assert!(result.events.iter().any(
            |e| matches!(e,CanvasEvent::NodeAdornmentClicked{node,slot:FOLD_SLOT,..} if *node==id)
        ));
        assert_eq!(store.graph().nodes[&id].pos, pos);
        assert_eq!(engine.view().measured_node_sizes(), before);
        assert_eq!(engine.view().node_size(id), Some(size));
        assert!(!store.can_undo());
    }
    #[test]
    fn excerpt_reflows_in_both_directions_from_resting_measurements() {
        let mut store = Store::new(tree::build().graph);
        let leaf = store
            .graph()
            .nodes
            .values()
            .find(|n| n.data.face == Face::Letters)
            .unwrap()
            .id;
        assert_eq!(
            store.graph().nodes[&leaf].sizing,
            jellyflow::NodeSizing::fixed_width(340.)
        );
        let sibling = store
            .graph()
            .nodes
            .values()
            .find(|n| n.data.title.starts_with("p. 115"))
            .unwrap()
            .id;
        let mut engine = CanvasEngine::new(ExtractionTree.profile());
        let mut gaps = vec![];
        for height in [130., 260., 130.] {
            store
                .update_node_data(leaf, |card| {
                    card.body = "A takeaway. ".repeat((height / 10.) as usize)
                })
                .unwrap();
            engine.fit_view(&store, SCREEN, 24., None);
            let mount = engine.begin_frame(&store, SCREEN);
            engine.finish_frame(
                &store,
                mount,
                [NodeMeasurement::new(
                    leaf,
                    CanvasSize::new(340., height),
                    PortMeasurement::Unreported,
                )],
            );
            assert_eq!(engine.view().node_size(leaf).unwrap().height, height);
            engine.clear_view_layout_overrides(None, false);
            tree::layout_expanded(&store, &mut engine);
            let map = engine
                .view()
                .view_layout_overrides()
                .values()
                .next()
                .unwrap();
            let gap = map[&sibling].y - map[&leaf].y;
            assert!(gap >= height);
            gaps.push(gap);
        }
        assert!(gaps[1] > gaps[0]);
        assert_eq!(gaps[0], gaps[2]);
    }
    #[test]
    fn live_cluster_chamfer_misses_and_follows_dragged_member() {
        let mut store = Store::new(graph::build().graph);
        let g = store.graph();
        let owner = graph::cluster_c(g).unwrap();
        assert_eq!(
            g.nodes
                .values()
                .filter(|n| n.is_container
                    && g.nodes
                        .values()
                        .filter(|m| m.container == Some(n.id))
                        .count()
                        >= 3)
                .count(),
            4
        );
        let mut engine = CanvasEngine::new(KnowledgeGraph.profile());
        engine.sync(&store);
        engine.set_container_hull(owner, Some(jellyflow::HullOptions::new(26., 20.)));
        let mount = engine.begin_frame(&store, SCREEN);
        let frame = engine.finish_frame(&store, mount, []);
        let hull = frame.container_hull(owner).unwrap();
        let outside = CanvasPoint::new(525., 420.);
        assert!(hull.bounds().contains_point(outside) && !hull.contains_point(outside));
        let at = engine.viewport().screen_point_for_canvas(outside).unwrap();
        assert_ne!(
            frame.hit_plan.pick(engine.view(), &store, at),
            jellyflow::HitTarget::Node(owner)
        );
        let start = ViewPoint::new(100., 460.);
        engine.dispatch(
            &mut store,
            CanvasInput::PointerDown(pointer(start, 0.)),
            InputContext::default(),
        );
        engine.dispatch(
            &mut store,
            CanvasInput::PointerMove(pointer(ViewPoint::new(150., 365.), 0.1)),
            InputContext::default(),
        );
        let mount = engine.begin_frame(&store, SCREEN);
        let live = engine.finish_frame(&store, mount, []);
        assert_ne!(live.container_hull(owner), Some(hull));
        assert_eq!(engine.view().container_hull(owner), Some(hull));
    }
    #[test]
    fn supporting_lane_precedes_risks_with_distinct_relation_slots() {
        let mut g = argument::build(measure).graph;
        let lane = |c| {
            bounds(
                g.nodes
                    .values()
                    .find(|n| n.is_container && n.data.color == c)
                    .unwrap(),
            )
        };
        assert!(lane(TEAL).bottom() <= lane(ROSE).top());
        let edge = *g.edges.keys().next().unwrap();
        g.edges.get_mut(&edge).unwrap().extra_labels.push(
            jellyflow::EdgeLabel::new("source")
                .with_placement(EdgeLabelPlacement::along_path(0.18)),
        );
        let mut engine = CanvasEngine::new(ArgumentFlow.profile());
        engine.fit_view(&g, SCREEN, 16., None);
        let mount = engine.begin_frame(&g, SCREEN);
        let frame = engine.finish_frame(&g, mount, []);
        let ids: std::collections::BTreeSet<_> = frame
            .edge_labels
            .iter()
            .map(|item| relation_id(item.edge, item.label_index))
            .collect();
        assert_eq!(ids.len(), 10);
        assert!(ids.contains(&relation_id(edge, 0)) && ids.contains(&relation_id(edge, 1)));
        assert!(engine.viewport().zoom >= 0.80, "{:?}", engine.viewport());
    }
    #[test]
    fn six_synthesis_cells_form_two_vertical_dot_chains() {
        let g = matrix::build().graph;
        let mut sockets = Vec::new();
        for edge in g.edges.values() {
            for endpoint in [
                (edge.source, edge.source_anchor),
                (edge.target, edge.target_anchor),
            ] {
                assert!(
                    !sockets.contains(&endpoint),
                    "Overlapping markers at {endpoint:?}"
                );
                sockets.push(endpoint);
            }
        }
        let panel = g
            .nodes
            .values()
            .find(|n| n.is_container && n.data.color == TEAL)
            .unwrap();
        let mut cells: Vec<_> = g
            .nodes
            .values()
            .filter(|n| n.container == Some(panel.id))
            .collect();
        cells.sort_by_key(|n| (n.pos.x as i32, n.pos.y as i32));
        assert_eq!(cells.len(), 6);
        for i in 0..3 {
            assert_eq!(cells[i].pos.y, cells[i + 3].pos.y);
            assert!(cells[i].pos.x < cells[i + 3].pos.x);
        }
        for column in cells.as_chunks::<3>().0 {
            for pair in column.windows(2) {
                assert_eq!(pair[0].pos.x, pair[1].pos.x);
                assert!(g.edges.values().any(|e| e.source == pair[0].id
                    && e.target == pair[1].id
                    && e.source_marker == EdgeMarkerKind::Circle
                    && e.target_marker == EdgeMarkerKind::Circle));
            }
        }
    }
    #[test]
    fn scrubber_steps_pan_to_era_and_stop_ticking() {
        let mut store = Store::new(timeline::build().graph);
        let profile = GenealogyTimeline.profile();
        let mut engine = CanvasEngine::new(profile);
        engine.fit_view(&store, SCREEN, 24., None);
        let mut era = None;
        for right in [true, true, true, true, false] {
            let index = timeline::next(era, right);
            era = Some(index);
            let before = engine.viewport();
            let target = timeline::center(index);
            engine.center_on_with_insets(
                SCREEN,
                target,
                before.zoom,
                profile.camera.safe_insets,
                Some(jellyflow::ViewportTransition::FAST),
            );
            assert!(engine.needs_tick());
            for _ in 0..24 {
                if !engine.needs_tick() {
                    break;
                }
                engine.dispatch(
                    &mut store,
                    CanvasInput::Tick { dt_secs: 1. / 60. },
                    InputContext::default(),
                );
            }
            assert!(!engine.needs_tick());
            assert_ne!(engine.viewport().pan, before.pan);
            assert!(
                (engine.viewport().screen_point_for_canvas(target).unwrap().x - SCREEN.width / 2.)
                    .abs()
                    < 0.01
            );
        }
    }
}
