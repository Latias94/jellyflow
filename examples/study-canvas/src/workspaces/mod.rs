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
    CanvasEvent, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, Edge, EdgeLabelPlacement,
    EdgeMarkerKind, EdgeRoute, EmphasisMode, Graph, GraphStore, Node, NodeEmphasis, NodeId,
    RevealOptions, RevealRestore, ViewEdgeId,
};
use jellyflow_gpui_kit::{
    CanvasAppearance, CanvasPaintContext, CanvasPaintLayer, EdgeStyle, EdgeStyleTarget, FlowCanvas,
    FlowCanvasEvent, MiniMapPlacement, NodeRenderContext, canvas_layer_painter,
    edge_label_renderer, edge_style_resolver, node_renderer,
};
use jellyflow_layout::{LayoutApplyOptions, LayoutRequest, layout};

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
        p.scene.compact_zoom = Some(0.29);
        p.scene.overview_zoom = Some(0.16);
        p.scene.lod_hysteresis = 0.04;
        p.scene.keep_selected_full_lod = true;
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
    Panel,
    Lane,
    Zone,
}
#[derive(Clone)]
struct Card {
    title: &'static str,
    body: &'static str,
    tags: &'static [&'static str],
    color: u32,
    face: Face,
}
impl Card {
    fn new(title: &'static str, body: &'static str, color: u32) -> Self {
        Self {
            title,
            body,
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
fn solve(graph: Document, request: LayoutRequest, routes: bool) -> Document {
    let result = layout(&graph, &request).expect("valid reference layout");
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
const LABEL_FONT: f32 = 14.;
fn label_size(window: &Window, text: &str) -> CanvasSize {
    CanvasSize::new(
        f32::from(shape(window, text, LABEL_FONT, INK).width).ceil() + 24.,
        26.,
    )
}

fn render_card(
    kind: WorkspaceKind,
    card: &Card,
    ctx: &NodeRenderContext,
    host: gpui_kit::WeakEntity<Research>,
) -> Div {
    let large = kind == ArgumentFlow;
    let z = ctx.zoom;
    let u = |v: f32| px(v * z);
    let (face, c, id) = (card.face, card.color, ctx.item.id);
    let base = div()
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .rounded(u(11.))
        .text_color(rgb(INK));
    if face == Face::Zone {
        return base;
    }
    if face == Face::Panel || face == Face::Lane {
        return base
            .bg(tint(c, 13))
            .border_1()
            .border_color(tint(c, 50))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(u(15.))
                    .when(face == Face::Lane && c == TEAL, |d| {
                        d.justify_end().pr(u(125.))
                    })
                    .h(u(36.))
                    .bg(tint(c, 21))
                    .text_size(u(if large {
                        17.
                    } else if face == Face::Lane {
                        15.
                    } else {
                        13.
                    }))
                    .text_color(rgb(c))
                    .font_weight(FontWeight::BOLD)
                    .child(card.title),
            )
            .when(face == Face::Lane, |el| {
                el.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(u(7.))
                        .bg(rgb(c)),
                )
            });
    }
    let halo = matches!(face, Face::Hub | Face::Gold);
    let fold = ctx.has_branch_children() || ctx.item.collapsed;
    let content = div()
        .size_full()
        .flex()
        .flex_col()
        .justify_center()
        .gap(u(6.))
        .px(u(14.))
        .when(fold, |d| d.pr(u(34.)))
        .when(face == Face::Chapter, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .text_color(rgb(c))
                    .text_size(u(12.))
                    .font_weight(FontWeight::BOLD)
                    .child(
                        div()
                            .rounded(u(3.))
                            .bg(rgb(c))
                            .border_l_4()
                            .border_color(tint(INK, 100))
                            .text_color(rgb(0xffffff))
                            .px(u(5.))
                            .py(u(6.))
                            .child("04"),
                    )
                    .child("COGNITIVE SCIENCE"),
            )
        })
        .when(face == Face::Milestone, |d| {
            d.child(
                div()
                    .text_size(u(12.))
                    .line_height(u(14.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(c))
                    .child(card.body),
            )
        })
        .child(
            div()
                .text_size(u(if large {
                    20.
                } else if halo || face == Face::Chapter {
                    17.
                } else {
                    15.
                }))
                .line_height(u(if large { 24. } else { 19. }))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if face == Face::Topic || halo { c } else { INK }))
                .child(card.title),
        )
        .when(!card.body.is_empty() && face != Face::Milestone, |d| {
            d.child(
                div()
                    .text_size(u(if large { 16. } else { 13. }))
                    .line_height(u(if large { 21. } else { 17. }))
                    .text_color(rgb(MUTED))
                    .child(card.body),
            )
        })
        .when(face == Face::Letters, |d| d.child(tree::letter_grid(z)))
        .when(!card.tags.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .gap(u(5.))
                    .children(card.tags.iter().map(|&tag| {
                        div()
                            .rounded_full()
                            .px(u(8.))
                            .py(u(2.))
                            .bg(tint(c, 22))
                            .text_color(rgb(c))
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(u(if large { 14. } else { 11. }))
                            .line_height(u(if large { 18. } else { 14. }))
                            .child(tag)
                    })),
            )
        });
    base.opacity(if ctx.emphasis() == NodeEmphasis::Dimmed {
        0.3
    } else {
        1.
    })
    .when(face != Face::Claim, |el| {
        el.bg(rgb(if face == Face::Gold {
            0xfff9e8
        } else {
            0xffffff
        }))
        .border_1()
        .border_color(tint(c, 65))
        .shadow_2xs()
    })
    .when(halo, |el| {
        el.border_2().border_color(tint(c, 180)).shadow_sm().child(
            div()
                .absolute()
                .inset(u(-5.))
                .border_color(tint(c, 37))
                .border_2()
                .rounded(u(16.)),
        )
    })
    .when(face == Face::Topic, |el| el.rounded_full().bg(tint(c, 32)))
    .when(face == Face::Card, |el| {
        el.child(
            div()
                .absolute()
                .top(u(10.))
                .bottom(u(10.))
                .left_0()
                .w(u(4.))
                .rounded_full()
                .bg(rgb(c)),
        )
    })
    .when(face == Face::Paper, |el| {
        el.child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .size(u(14.))
                .rounded_tr(u(10.))
                .rounded_bl(u(10.))
                .bg(rgb(c)),
        )
    })
    .when(ctx.item.selected || ctx.item.hovered, |el| {
        el.border_2().border_color(rgb(c))
    })
    .child(content)
    .when(fold, |el| {
        el.child(
            ctx.nodrag(
                div()
                    .id(SharedString::from(format!("fold-{id}")))
                    .absolute()
                    .right(u(5.))
                    .top(u((ctx.item.known_size.height - 26.) / 2.))
                    .size(u(26.))
                    .rounded_full()
                    .border_1()
                    .border_color(tint(c, 90))
                    .bg(rgb(0xffffff))
                    .text_color(rgb(c))
                    .text_size(u(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(tint(c, 45)))
                    .child(if ctx.item.collapsed { "+" } else { "−" })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        let _ = host.update(cx, |this, cx| this.fold(id, window, cx));
                    }),
            ),
        )
    })
}

pub(crate) fn can_restore(gesture: bool, pending_drag: bool) -> bool {
    !gesture && !pending_drag
}

pub(crate) struct Research {
    kind: WorkspaceKind,
    store: Entity<Store>,
    canvas: Entity<FlowCanvas<Store>>,
    filters: Vec<(&'static str, Vec<NodeId>)>,
    active: usize,
    legend: &'static str,
    initial_fit: bool,
    returns: Vec<(RevealRestore, Option<NodeId>)>,
    review: Option<NodeId>,
}
impl Research {
    pub fn new(kind: WorkspaceKind, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Scene {
            graph,
            filters,
            legend,
            paint,
        } = kind.build(|text| label_size(window, text));
        let store = cx.new(|_| {
            let mut store = Store::new(graph);
            let mut policy = store.policy();
            policy.allow_duplicate_node_edges = kind == KnowledgeGraph;
            policy.default_deletable = false;
            store.set_policy(policy);
            store
        });
        let host = cx.weak_entity();
        let labels = host.clone();
        let canvas = cx.new(|cx| {
            let mut appearance = CanvasAppearance::default();
            appearance.minimap = MiniMapPlacement::Hidden;
            appearance.theme.background = rgb(match kind {
                ExtractionTree | SynthesisMatrix => 0xf7f7f2,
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
                    .map_or_else(div, |n| render_card(kind, &n.data, ctx, host.clone()))
            });
            FlowCanvas::new(kind.slug(), store.clone(), renderer, cx)
                .with_profile(kind.profile())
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
                                b.origin,
                                b.size.height,
                                TextAlign::Center,
                                Some(b.size.width),
                                window,
                                cx,
                            );
                        }
                    },
                ))
                .with_edge_style_resolver(edge_style_resolver(
                    |store: &Entity<Store>, target, cx| {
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
                        let size = label_size(window, label);
                        let host = labels.clone();
                        div()
                            .id(SharedString::from(format!("relation-{}", e.id)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(size.width * z))
                            .h(px(size.height * z))
                            .rounded_full()
                            .shadow_2xs()
                            .bg(rgb(if kind == ArgumentFlow { c } else { 0xffffff }))
                            .border_1()
                            .border_color(tint(c, 125))
                            .text_size(px(LABEL_FONT * z))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if kind == ArgumentFlow { 0xffffff } else { c }))
                            .opacity(if ctx.item.emphasis == NodeEmphasis::Dimmed {
                                0.28
                            } else {
                                1.
                            })
                            .child(label.to_owned())
                            .cursor_pointer()
                            .hover(move |s| s.border_color(rgb(c)))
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
                ))
        });
        cx.subscribe(&canvas, |this, _, event, cx| match event {
            FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged { selection, .. }) => {
                this.review = selection.nodes.first().copied();
                cx.notify();
            }
            FlowCanvasEvent::Engine(
                CanvasEvent::ViewportChanged { .. } | CanvasEvent::NodeFoldToggled { .. },
            )
            | FlowCanvasEvent::GraphMutated => cx.notify(),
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
            initial_fit: true,
            returns: vec![],
            review: None,
        }
    }
    fn fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.canvas.update(cx, |canvas, cx| {
            let top = if matches!(self.kind, ArgumentFlow | GenealogyTimeline) {
                56.
            } else {
                0.
            };
            canvas.set_safe_insets(
                jellyflow::ViewInsets::new(
                    top,
                    0.,
                    if self.filters.is_empty() { 0. } else { 40. },
                    0.,
                ),
                cx,
            );
            canvas.fit_view(36., None, window, cx);
        });
        cx.notify();
    }
    fn fold(&mut self, id: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        tree::toggle(self, id, window, cx);
    }
    fn reveal(&mut self, id: NodeId, cx: &mut Context<Self>) {
        if let Some(plan) = self.canvas.update(cx, |canvas, cx| {
            canvas.reveal_node(id, RevealOptions::default(), None, cx)
        }) {
            self.returns.push((plan.restore, self.review));
            self.review = Some(id);
            cx.notify();
        }
    }
    pub fn restore(&mut self, cx: &mut Context<Self>) -> bool {
        if !can_restore(self.canvas.read(cx).has_active_gesture(), false) {
            return false;
        }
        let Some((stop, previous)) = self.returns.pop() else {
            return false;
        };
        self.review = previous;
        self.canvas
            .update(cx, |canvas, cx| canvas.restore_reveal(&stop, None, cx));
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
    div()
        .id(label)
        .flex_none()
        .px(px(13.))
        .h(px(30.))
        .flex()
        .items_center()
        .rounded_full()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .text_color(rgb(if active { 0xffffff } else { MUTED }))
        .bg(rgb(if active { INK } else { 0xffffff }))
        .hover(move |s| s.bg(rgb(if active { BLUE } else { 0xeef2fa })))
        .active(|s| s.bg(rgb(0xc1d4ed)))
        .child(label)
}
impl Render for Research {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Fit once after the first viewport measurement.
        if std::mem::take(&mut self.initial_fit) {
            cx.on_next_frame(window, Self::fit);
        }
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
                            .when(!self.filters.is_empty(), |d| {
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
                            .text_color(rgb(MUTED))
                            .child(div().flex_1().min_w_0().truncate().child(self.legend))
                            .child(button("−", false).on_click(cx.listener(|this, _, w, cx| {
                                this.canvas.update(cx, |c, cx| c.zoom_by(0.8, None, w, cx))
                            })))
                            .child(format!("{:.0}%", 100. * zoom))
                            .child(button("+", false).on_click(cx.listener(|this, _, w, cx| {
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
    let mut stops = vec![plan.restore];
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
    let escape = |engine: &mut CanvasEngine, stops: &mut Vec<RevealRestore>| {
        if can_restore(engine.has_active_gesture(), false) {
            stops.pop()
        } else {
            None
        }
    };
    assert!(escape(&mut engine, &mut stops).is_none());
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
    let stop = escape(&mut engine, &mut stops).unwrap();
    engine.restore_reveal(store, &stop, None);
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
    fn routed_pills_clear_cards_and_each_other_at_initial_fit() {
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
    fn research_escape_cancels_drag_before_returning() {
        let graph = tree::build().graph;
        let leaf = graph
            .nodes
            .values()
            .find(|n| n.data.face == Face::Letters)
            .unwrap()
            .id;
        let mut store = Store::new(graph);
        assert_drag_before_return(&mut store, ExtractionTree.profile(), leaf);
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
        engine.set_view_collapsed(&store, branch, Some(true));
        engine.select_node(&store, Some(branch));
        let before = engine.viewport();
        let plan = engine
            .plan_reveal(
                &store,
                jellyflow::RevealTarget::Node(leaf),
                jellyflow::ViewSize::new(480., 400.),
                RevealOptions::default(),
            )
            .unwrap();
        engine.apply_reveal(&store, &plan, None);
        assert!(!engine.view().is_collapsed(branch));
        assert_eq!(engine.viewport().zoom, before.zoom);
        assert!(engine.view().selection().nodes.contains(&branch));
        engine.restore_reveal(&store, &plan.restore, None);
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
        let mut labels = 0;
        for edge in g.edges.values().filter(|e| e.label.is_some()) {
            assert_ne!(
                g.nodes[&edge.source].container,
                g.nodes[&edge.target].container
            );
            assert!(
                matches!(edge.label_placement,EdgeLabelPlacement::AlongPath{progress,normal_offset,..} if (0.1..0.9).contains(&progress)&&normal_offset!=0.)
            );
            labels += 1;
        }
        assert!(labels >= 4);
    }
}
