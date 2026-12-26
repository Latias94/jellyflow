//! Independent documents and cameras share a small egui rendering layer.
mod argument;
mod graph;
mod matrix;
mod timeline;
mod tree;

use egui::{
    Color32, FontId, Painter, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, vec2,
};
use jellyflow::{
    AdornmentPlacement, CanvasEvent, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, Edge,
    EdgeAnchor, EdgeMarkerKind, EdgeRoute, EmphasisMode, Graph, GraphStore, HandlePosition, Node,
    NodeEmphasis, NodeId, NodeLayer, TextDragPolicy, ViewInsets, ViewPoint, ViewRect, ViewSize,
    ViewportTransform, ViewportTransition,
};
use jellyflow_egui::{
    CanvasPaintContext, CanvasPaintLayer, CanvasTheme, EdgeLabelContext, EdgeStyle,
    EdgeStyleTarget, FlowCanvasCallbacks, FlowCanvasState, NodeAdornmentContext, NodeAdornments,
    NodeRenderContext, ScreenOverlay,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResearchArchetype {
    ExtractionTree,
    KnowledgeGraph,
    ArgumentFlow,
    SynthesisMatrix,
    GenealogyTimeline,
}

impl ResearchArchetype {
    const ALL: [Self; 5] = [
        Self::ExtractionTree,
        Self::KnowledgeGraph,
        Self::ArgumentFlow,
        Self::SynthesisMatrix,
        Self::GenealogyTimeline,
    ];
    pub const fn slug(self) -> &'static str {
        match self {
            Self::ExtractionTree => "tree",
            Self::KnowledgeGraph => "graph",
            Self::ArgumentFlow => "argument",
            Self::SynthesisMatrix => "matrix",
            Self::GenealogyTimeline => "timeline",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ExtractionTree => "Extraction Tree",
            Self::KnowledgeGraph => "Knowledge Graph",
            Self::ArgumentFlow => "Argument Flow",
            Self::SynthesisMatrix => "Synthesis Matrix",
            Self::GenealogyTimeline => "Genealogy Timeline",
        }
    }

    pub const fn tagline(self) -> &'static str {
        match self {
            Self::ExtractionTree => "Trace a chapter from learning goals to page excerpts.",
            Self::KnowledgeGraph => "Compare competing accounts of how knowledge is represented.",
            Self::ArgumentFlow => "Does retrieval practice improve long-term retention?",
            Self::SynthesisMatrix => "Compare four papers on language model transfer.",
            Self::GenealogyTimeline => "Follow the shift from word vectors to reasoning models.",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|a| a.slug().eq_ignore_ascii_case(slug))
    }

    fn build(self) -> Diagram {
        match self {
            Self::ExtractionTree => tree::build(),
            Self::KnowledgeGraph => graph::build(),
            Self::ArgumentFlow => argument::build(),
            Self::SynthesisMatrix => matrix::build(),
            Self::GenealogyTimeline => timeline::build(),
        }
    }
}

pub struct ResearchScene {
    active: ResearchArchetype,
    diagrams: [Diagram; 5],
    normal_themes: [CanvasTheme; 5],
    review: tree::Review,
}

impl ResearchScene {
    pub fn new(hash: &str) -> Self {
        let diagrams = ResearchArchetype::ALL.map(ResearchArchetype::build);
        let mut scene = Self {
            active: ResearchArchetype::ExtractionTree,
            normal_themes: diagrams
                .each_ref()
                .map(|d| d.canvas.appearance.theme.clone()),
            diagrams,
            review: tree::Review::default(),
        };
        scene.follow_hash(hash);
        scene
    }

    pub(crate) fn cancel_review(&mut self) {
        self.review
            .cancel(&mut self.diagrams[ResearchArchetype::ExtractionTree as usize]);
    }
    pub fn follow_hash(&mut self, hash: &str) {
        let path = hash.trim().trim_start_matches('#');
        if path.eq_ignore_ascii_case("research") {
            self.switch_to(ResearchArchetype::ExtractionTree);
        } else if let Some((base, slug)) = path.split_once('/')
            && base.eq_ignore_ascii_case("research")
            && let Some(view) = ResearchArchetype::from_slug(slug)
        {
            self.switch_to(view);
        }
    }

    fn switch_to(&mut self, view: ResearchArchetype) {
        if view != self.active {
            self.cancel_review();
            self.active = view;
            self.diagrams[view as usize].last_fitted_viewport = None;
        }
    }

    pub(crate) fn lab_canvas(&mut self) -> (&mut FlowCanvasState, &CanvasTheme, ResearchArchetype) {
        let i = self.active as usize;
        (
            &mut self.diagrams[i].canvas,
            &self.normal_themes[i],
            self.active,
        )
    }

    pub fn active_zoom(&self) -> f32 {
        self.diagrams[self.active as usize]
            .canvas
            .engine
            .viewport()
            .zoom
    }

    pub fn status(&self) -> &'static str {
        match self.active {
            ResearchArchetype::ExtractionTree => {
                "Use + / − to fold a topic. Choose a review item to reveal it. Esc restores the previous view."
            }
            ResearchArchetype::KnowledgeGraph => {
                "Select a relationship by clicking its label. Rose marks a contradiction and green marks support."
            }
            ResearchArchetype::ArgumentFlow => {
                "Follow the green evidence and coral objections to the synthesis. Select a label to inspect its route."
            }
            ResearchArchetype::SynthesisMatrix => {
                "Filled sockets mark sources, open rings mark connections and bars mark limits."
            }
            ResearchArchetype::GenealogyTimeline => {
                "Drag the timeline or focus it and press Left / Right to pan. Dashed arcs link tracks."
            }
        }
    }

    pub fn ui_toolbar(&mut self, ui: &mut Ui) -> Option<String> {
        self.toolbar_with_lab(ui, &mut false)
    }

    pub(crate) fn toolbar_with_lab(&mut self, ui: &mut Ui, lab_open: &mut bool) -> Option<String> {
        let mut hash = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            ui.spacing_mut().button_padding = vec2(9., 5.);
            for view in ResearchArchetype::ALL {
                if ui
                    .selectable_label(self.active == view, RichText::new(view.label()).strong())
                    .clicked()
                {
                    self.switch_to(view);
                    hash = Some(format!("#research/{}", view.slug()));
                }
            }
            ui.separator();
            let d = &mut self.diagrams[self.active as usize];
            if ui.button("Fit View").clicked() {
                d.fit = Some(Some(ViewportTransition::SPRING));
            }
            if ui.button("Reset").clicked() {
                *d = self.active.build();
                if self.active == ResearchArchetype::ExtractionTree {
                    self.review = tree::Review::default();
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(self.active.tagline()).color(SLATE));
            ui.separator();
            let d = &mut self.diagrams[self.active as usize];
            match self.active {
                ResearchArchetype::ExtractionTree => {
                    let mut visible = self.review.open && !*lab_open;
                    if ui.checkbox(&mut visible, "Outline & Review").changed() {
                        self.review.open = visible;
                        *lab_open = false;
                    }
                }
                ResearchArchetype::ArgumentFlow => {
                    ui.checkbox(&mut d.guides, "Stage headers");
                }
                ResearchArchetype::SynthesisMatrix => {
                    ui.checkbox(&mut d.guides, "Alignment guides");
                }
                _ => {
                    for index in 0..d.filters.len() {
                        if ui
                            .selectable_label(index == d.filter, d.filters[index].0)
                            .clicked()
                        {
                            d.set_filter(index);
                        }
                    }
                }
            }
        });
        hash
    }

    pub fn ui_canvas(&mut self, ui: &mut Ui) {
        self.canvas_with_lab(ui, false);
    }

    pub(crate) fn canvas_with_lab(&mut self, ui: &mut Ui, lab_open: bool) {
        let d = &mut self.diagrams[self.active as usize];
        if self.active == ResearchArchetype::ExtractionTree {
            self.review.show(ui, d, lab_open);
        }
        ui.push_id(self.active.slug(), |ui| {
            if let Some(node) = d.show(ui) {
                self.review.fold(d, node);
                d.canvas
                    .sync_host_mutations(ui.ctx(), &d.store, "Update research canvas");
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn test_node_by_title(&self, title: &str) -> NodeId {
        let d = &self.diagrams[self.active as usize];
        d.store
            .graph()
            .nodes
            .values()
            .find(|n| n.data.title == title)
            .unwrap_or_else(|| panic!("missing research node titled '{title}'"))
            .id
    }

    #[cfg(test)]
    pub(crate) fn test_adornment_center(&self, node: NodeId) -> Option<ViewPoint> {
        let d = &self.diagrams[self.active as usize];
        let view = d.canvas.engine.view();
        let rect = view.node_rect(&d.store, node)?;
        let vp = d.canvas.engine.viewport();
        let hp = d.canvas.engine.hit_plan()?;
        let cy = rect.center()?.y;
        for dx in [0.0_f32, 6.0, -6.0, 12.0, -12.0] {
            for base_x in [rect.right(), rect.left()] {
                if let Some(pt) = vp.screen_point_for_canvas(CanvasPoint::new(base_x + dx, cy))
                    && matches!(
                        hp.pick(view, &d.store, pt),
                        jellyflow::HitTarget::NodeAdornment(hit, _) if hit == node
                    )
                {
                    return Some(pt);
                }
            }
        }
        vp.screen_point_for_canvas(CanvasPoint::new(rect.right(), cy))
    }

    #[cfg(test)]
    pub(crate) fn test_node_center_view(&self, node: NodeId) -> Option<ViewPoint> {
        let d = &self.diagrams[self.active as usize];
        let center = d.canvas.engine.view().node_rect(&d.store, node)?.center()?;
        d.canvas.engine.viewport().screen_point_for_canvas(center)
    }
}

const INK: Color32 = Color32::from_rgb(30, 45, 65);
const SLATE: Color32 = Color32::from_rgb(76, 93, 112);
const BLUE: Color32 = Color32::from_rgb(36, 111, 171);
const GREEN: Color32 = Color32::from_rgb(16, 126, 99);
const VIOLET: Color32 = Color32::from_rgb(113, 83, 176);
const ROSE: Color32 = Color32::from_rgb(191, 69, 88);
const ORANGE: Color32 = Color32::from_rgb(192, 94, 39);
const GOLD: Color32 = Color32::from_rgb(170, 112, 13);
const WHITE: Color32 = Color32::WHITE;
fn tint(c: Color32, f: f32) -> Color32 {
    WHITE.lerp_to_gamma(c, f)
}

type Document = Graph<Card, EdgeStyle>;
type Store = GraphStore<Card, EdgeStyle>;
#[derive(Clone, Debug, PartialEq)]
struct Card {
    title: &'static str,
    detail: String,
    accent: Color32,
    tags: &'static [&'static str],
}

fn card(
    kind: &str,
    title: &'static str,
    detail: &'static str,
    accent: Color32,
    [x, y, w, h]: [f32; 4],
) -> Node<Card> {
    let mut node = Node::new(
        kind,
        CanvasPoint::new(x, y),
        Card {
            title,
            detail: detail.into(),
            accent,
            tags: &[],
        },
    )
    .with_fixed_size(CanvasSize::new(w, h));
    node.deletable = Some(false);
    node
}

fn container(title: &'static str, accent: Color32, bounds: [f32; 4]) -> Node<Card> {
    let mut node = card("frame", title, "", accent, bounds)
        .with_is_container(true)
        .with_z_index(-1);
    node.draggable = Some(false);
    node.selectable = Some(false);
    node
}

fn wire(from: NodeId, to: NodeId, color: Color32) -> Edge<EdgeStyle> {
    Edge::with_anchors(
        from,
        EdgeAnchor::side(HandlePosition::Right),
        to,
        EdgeAnchor::side(HandlePosition::Left),
        EdgeStyle::default().with_color(color).with_width(1.8),
    )
    .with_route(EdgeRoute::bezier())
    .with_target_marker(EdgeMarkerKind::ArrowClosed)
}

fn bounds(node: &Node<Card>) -> CanvasRect {
    node.rect_with_fallback(None, CanvasSize::default())
}

type CardRenderer = fn(&mut Ui, &mut NodeRenderContext<'_>, &Node<Card>, Rect, f32);
type Ornament = fn(&Painter, &Store, &NodeAdornmentContext, &mut NodeAdornments<'_>);

enum Hud {
    Scorecard,
    Scrubber,
}

struct Diagram {
    store: Store,
    canvas: FlowCanvasState,
    // A pending fit carries a transition only when it should animate.
    fit: Option<Option<ViewportTransition>>,
    last_fitted_viewport: Option<ViewportTransform>,
    guides: bool,
    filters: Vec<(&'static str, EmphasisMode)>,
    filter: usize,
    render: CardRenderer,
    layer: fn(&Painter, &Store, &CanvasPaintContext),
    // Include headings and painted zones outside the graph in Fit View.
    decoration: Option<CanvasRect>,
    live_decoration: Option<fn(&Store) -> CanvasRect>,
    prepare: Option<fn(&mut Diagram, &Painter)>,
    adorn: Option<Ornament>,
    hud: Option<Hud>,
    timeline: Option<jellyflow_layout::TimelineGeometry>,
    matrix: Option<jellyflow_layout::MatrixGeometry>,
    excerpt: Option<tree::Excerpt>,
}

impl Diagram {
    fn new(graph: Document, mut profile: CanvasProfile, render: CardRenderer) -> Self {
        profile.scene.minimap.placement = jellyflow::MiniMapPlacement::Hidden;
        profile.text = TextDragPolicy::SelectWhenSelected;
        profile.connection.show_node_connect_handles = false;
        profile
            .drop
            .set_edge_drop_mode(jellyflow::EdgeDropMode::Disabled);
        profile.scene.show_bend_handles = false;
        profile.scene.show_reconnect_knobs = false;
        let mut canvas =
            FlowCanvasState::new(profile.with_motion_preset(jellyflow::MotionPreset::Snappy))
                .with_appearance(crate::canvas_appearance());
        canvas.appearance.theme = CanvasTheme::light();
        Self {
            store: Store::new(graph),
            canvas,
            fit: Some(None),
            last_fitted_viewport: None,
            guides: true,
            filters: vec![],
            filter: 0,
            render,
            layer: |_, _, _| {},
            decoration: None,
            live_decoration: None,
            adorn: None,
            hud: None,
            timeline: None,
            matrix: None,
            excerpt: None,
            prepare: None,
        }
    }

    fn set_filter(&mut self, index: usize) {
        if let Some((_, mode)) = self.filters.get(index) {
            self.filter = index;
            self.canvas.set_emphasis_mode(mode.clone());
        }
    }

    fn show(&mut self, ui: &mut Ui) -> Option<NodeId> {
        let available = ui.available_size();
        let size = ViewSize::new(available.x, available.y);
        if !size.is_positive_finite() {
            return None;
        }
        self.canvas
            .engine
            .set_reduce_motion(self.canvas.reduce_motion);
        if let Some(prepare) = self.prepare.take() {
            prepare(self, ui.painter());
        }
        let editing = tree::before_canvas(self, ui);
        let blocked = jellyflow_egui::ime_state(ui.ctx()).blocked;
        if !blocked
            && self.canvas.is_camera_preview_active()
            && ui.input_mut(|i| {
                !i.focused || i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
            })
        {
            self.canvas.cancel_camera_preview(None);
        }
        if !blocked
            && !editing
            && !self.canvas.engine.has_active_gesture()
            && !self.canvas.has_text_selection(ui.ctx())
            && (self.filter != 0 || self.canvas.engine.view().focus_root().is_some())
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            if self.filter != 0 {
                self.set_filter(0);
            } else {
                self.canvas.set_focus_root(&self.store, None);
                tree::reflow(self, false);
            }
        }
        let hud = self.hud.as_mut().map(|kind| {
            let width: f32 = match kind {
                Hud::Scorecard => 392.,
                Hud::Scrubber => 620.,
            };
            let rect = Rect::from_center_size(
                egui::pos2(available.x * 0.5, available.y - 34.),
                vec2(width.min((available.x - 24.).max(1.)), 44.),
            );
            self.canvas.set_occluders(&[ViewRect::new(
                ViewPoint::new(rect.left(), rect.top()),
                ViewSize::new(rect.width(), rect.height()),
            )]);
            (
                kind,
                rect.translate(ui.available_rect_before_wrap().min.to_vec2()),
            )
        });
        let extra_bounds = self
            .live_decoration
            .filter(|_| self.guides)
            .map(|bounds| bounds(&self.store))
            .or(self.decoration);
        self.canvas.set_extra_content_bounds(extra_bounds);
        if self.fit.is_none()
            && self.canvas.engine.viewport_size().width != size.width
            && self
                .last_fitted_viewport
                .is_none_or(|v| self.canvas.engine.viewport() == v)
        {
            self.fit = Some(None);
        }
        if let Some(transition) = self.fit {
            let overlay = self.canvas.debug_overlay();
            let engine = &mut self.canvas.engine;
            engine.sync(&self.store);
            if let Some(rect) = engine.view().content_bounds(&self.store, false) {
                let pad = (size.width * 0.022).min(26.);
                let mut insets = ViewInsets::all(pad);
                if matches!(overlay, jellyflow::DebugOverlayOptions::Active(l) if l.stats_hud) {
                    insets.top = 90.;
                }
                if hud.is_some() {
                    insets.bottom = 68.;
                }
                engine.fit_bounds_with_insets(rect, size, insets, transition);
                self.last_fitted_viewport = Some(engine.viewport_destination());
                self.fit = None;
            }
        }
        let mut edit = None;
        let mut draw = |ui: &mut Ui, store: &Store, nc: &mut NodeRenderContext<'_>| {
            let Some(node) = store.graph().nodes.get(&nc.id()) else {
                return;
            };
            nc.set_accessible_label(node.data.title);
            let z = nc.zoom;
            let mut extent = nc.rect.size();
            let report = node.kind == "report";
            if report && !nc.item.shows_full_detail() {
                ui.allocate_exact_size(extent, Sense::hover());
                let p = ui.painter().with_clip_rect(nc.rect);
                surface(&p, nc.rect, z, node.data.accent, false);
                line(
                    &p,
                    nc.rect.shrink(3.),
                    node.data.title,
                    (16. * z).min(nc.rect.height() * 0.6),
                    INK,
                );
                return;
            }
            if report && !nc.item.resizing && !nc.item.animating_size {
                extent.y = tree::report_height(ui.painter(), &node.data.detail) * z;
            }
            let (rect, _) = ui.allocate_exact_size(extent, Sense::hover());
            if nc.emphasis() == NodeEmphasis::Dimmed && !nc.item.selected && !node.is_container {
                ui.set_opacity(0.32);
            }
            (self.render)(ui, nc, node, rect, z);
            if report && !editing && !ui.is_sizing_pass() && tree::edit_button(ui, nc, rect) {
                edit = Some(nc.id());
            }
            let p = ui.painter();
            if !node.is_container && node.kind != "claim" && (nc.item.selected || nc.item.hovered) {
                let radius = if node.kind == "theme" && self.excerpt.is_some() {
                    ((rect.height() + 4.) * 0.5).min(255.) as u8
                } else {
                    (10. * z + 2.).round().min(255.) as u8
                };
                p.rect_stroke(
                    rect.expand(2.),
                    radius,
                    Stroke::new(if nc.item.selected { 2. } else { 1. }, node.data.accent),
                    StrokeKind::Outside,
                );
            }
        };
        let mut style = |s: &Store, target: EdgeStyleTarget| match target {
            EdgeStyleTarget::Edge { item, .. } if target.is_derived_structural() => {
                EdgeStyle::default()
                    .with_color(
                        s.graph()
                            .nodes
                            .get(&item.target)
                            .map_or(SLATE, |node| node.data.accent),
                    )
                    .with_width(2.)
            }
            _ => target
                .authored_edge()
                .and_then(|id| s.graph().edges.get(&id))
                .map_or_else(EdgeStyle::default, |edge| edge.data),
        };
        let mut layer = |p: &Painter, s: &Store, f: &CanvasPaintContext| {
            if let Some(axis) = &self.timeline {
                timeline::epochs(p, axis, f);
            } else if let Some(grid) = &self.matrix {
                matrix::hairlines(p, s, grid, f);
            } else {
                (self.layer)(p, s, f);
            }
        };
        let mut resolve_size = |p: &Painter, s: &Store, ctx: &EdgeLabelContext| {
            s.graph()
                .edges
                .get(&ctx.item.edge)
                .map_or(Vec2::ZERO, |edge| {
                    label_extent(p, &ctx.text, ctx.zoom, edge.data)
                })
        };
        let mut label = |ui: &mut Ui, s: &Store, ctx: EdgeLabelContext| {
            let Some(edge) = s.graph().edges.get(&ctx.item.edge) else {
                return;
            };
            let style = edge.data;
            let mut p = ui.painter().clone();
            if jellyflow::should_dim_edge_label(
                ctx.item.selected,
                ctx.item.hovered,
                ctx.attach_target,
                ctx.item.emphasis == NodeEmphasis::Dimmed,
            ) {
                p.set_opacity(0.32);
            }
            let active = ctx.item.selected || ctx.item.hovered;
            let mut color = if active {
                INK
            } else {
                style.color.unwrap_or(SLATE)
            };
            if !matches!(style.label_knockout, jellyflow::LabelKnockout::Padding(_)) {
                p.rect_filled(ctx.rect, 40, color);
                color = WHITE;
            } else if active {
                p.hline(
                    ctx.rect.x_range(),
                    ctx.rect.bottom() - 0.5,
                    Stroke::new(1., color),
                );
            }
            p.text(
                ctx.rect.center(),
                egui::Align2::CENTER_CENTER,
                ctx.text,
                FontId::proportional(15. * ctx.zoom),
                color,
            );
        };
        let painter = ui.painter().clone();
        let mut hovered_fold = None;
        let mut adorn = |s: &Store, c: &NodeAdornmentContext, a: &mut NodeAdornments<'_>| {
            if let Some(draw) = self.adorn {
                draw(&painter, s, c, a);
                if c.is_slot_hovered(tree::FOLD)
                    && c.item.accepts_adornments()
                    && let Some(node) = s.graph().nodes.get(&c.item.id)
                {
                    let center = if node.kind == "claim" {
                        c.node_rect.right_bottom()
                    } else {
                        c.node_rect.right_center()
                    };
                    hovered_fold = Some((
                        c.item.id,
                        Rect::from_center_size(center, Vec2::splat((24. * c.zoom).max(22.))),
                    ));
                }
            }
        };
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        cb.edge_style = Some(&mut style);
        if self.guides {
            cb.on_paint_layer(&mut layer);
        }
        cb.edge_label = Some(ScreenOverlay::with_size_resolver(
            &mut resolve_size,
            &mut label,
        ));
        cb.node_adornments = Some(&mut adorn);
        let response = self.canvas.show(ui, &mut self.store, &mut cb);
        if let Some((id, rect)) = hovered_fold
            && !editing
        {
            crate::fold_tooltip(ui, self.canvas.engine.view(), id, rect);
        }
        if let Some((kind, r)) = hud {
            surface(ui.painter(), r, 1., SLATE, false);
            match kind {
                Hud::Scorecard => argument::scorecard(ui, r),
                Hud::Scrubber => {
                    if let Some(axis) = &self.timeline {
                        timeline::scrubber(ui, r, &mut self.canvas, size, axis);
                    }
                }
            }
        }
        if self.excerpt.is_some() {
            if response.changed
                || response.events.iter().any(|event| {
                    matches!(
                        event,
                        CanvasEvent::NodeFoldToggled { .. } | CanvasEvent::FocusRootChanged { .. }
                    )
                })
            {
                tree::reflow(self, true);
            }
            tree::update(self, ui.ctx(), edit);
        }
        self.canvas
            .sync_host_mutations(ui.ctx(), &self.store, "Update research canvas");
        if editing {
            return None;
        }
        response.events.into_iter().find_map(|event| match event {
            CanvasEvent::NodeAdornmentClicked {
                node,
                slot: tree::FOLD,
            } => Some(node),
            _ => None,
        })
    }
}

pub(crate) fn label_extent(p: &Painter, text: &str, zoom: f32, style: EdgeStyle) -> Vec2 {
    let size = p
        .layout_no_wrap(text.into(), FontId::proportional(15. * zoom), WHITE)
        .size();
    if matches!(style.label_knockout, jellyflow::LabelKnockout::Padding(_)) {
        size
    } else {
        size + vec2(20., 9.) * zoom
    }
}

// A child Ui keeps the label's real egui selection region aligned with the
// card artwork without extending the parent layout or its canonical size.
fn body(
    ui: &mut Ui,
    nc: &mut NodeRenderContext<'_>,
    r: Rect,
    text: &str,
    size: f32,
    color: Color32,
) {
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        FontId::proportional(size),
        color,
        r.width(),
    );
    job.halign = egui::Align::Center;
    let galley = ui.painter().layout_job(job);
    selectable_galley(ui, nc, r, galley);
}

fn selectable_galley(
    ui: &mut Ui,
    nc: &mut NodeRenderContext<'_>,
    r: Rect,
    galley: std::sync::Arc<egui::Galley>,
) {
    let rect = Rect::from_center_size(r.center(), galley.size());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    nc.selectable_text(&mut child, galley);
}

fn line_galley(
    p: &Painter,
    r: Rect,
    text: &str,
    size: f32,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    let galley = p.layout_no_wrap(text.to_owned(), FontId::proportional(size), color);
    if galley.size().x > r.width() {
        p.layout_no_wrap(
            text.to_owned(),
            FontId::proportional(size * r.width() / galley.size().x),
            color,
        )
    } else {
        galley
    }
}

fn line(p: &Painter, r: Rect, text: &str, size: f32, color: Color32) {
    if !text.is_empty() && r.is_positive() {
        let galley = line_galley(p, r, text, size, color);
        p.galley(r.center() - galley.size() * 0.5, galley, color);
    }
}

fn selectable_line(
    ui: &mut Ui,
    nc: &mut NodeRenderContext<'_>,
    r: Rect,
    text: &str,
    size: f32,
    color: Color32,
) {
    if !text.is_empty() && r.is_positive() {
        let galley = line_galley(ui.painter(), r, text, size, color);
        selectable_galley(ui, nc, r, galley);
    }
}

fn surface(p: &Painter, r: Rect, z: f32, color: Color32, featured: bool) {
    if featured {
        for gap in [9., 5., 2.] {
            p.rect_filled(
                r.expand(gap * z),
                (14. * z) as u8,
                color.gamma_multiply(0.07),
            );
        }
    } else {
        p.rect_filled(
            r.expand(1. * z).translate(vec2(0., 1.5 * z)),
            (11. * z) as u8,
            INK.gamma_multiply(0.03),
        );
        p.rect_filled(
            r.translate(vec2(0., 2.5 * z)),
            (10. * z) as u8,
            INK.gamma_multiply(0.055),
        );
    }
    let (fill, border) = if featured {
        (tint(color, 0.085), color)
    } else {
        (WHITE, tint(color, 0.30))
    };
    p.rect(
        r,
        (10. * z) as u8,
        fill,
        Stroke::new(if featured { 2. * z } else { 1. }, border),
        StrokeKind::Inside,
    );
}

fn caption(ui: &mut Ui, nc: &mut NodeRenderContext<'_>, r: Rect, z: f32, card: &Card) {
    let row = |offset| {
        Rect::from_center_size(
            r.center() + vec2(0., offset * z),
            vec2(r.width() - 24. * z, 22. * z),
        )
    };
    body(ui, nc, row(-14.), card.title, 17. * z, INK);
    body(ui, nc, row(15.), &card.detail, 14. * z, SLATE);
}

fn badge(p: &Painter, r: Rect, z: f32, text: &str, accent: Color32) {
    p.rect_filled(r, 40, tint(accent, 0.14));
    line(p, r.shrink2(vec2(6. * z, 0.)), text, 12. * z, accent);
}

#[cfg(test)]
mod interaction_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StudioTab;
    use ResearchArchetype::*;
    use jellyflow::EdgeLabelPlacement;

    fn frame(scene: &mut ResearchScene, ctx: &egui::Context, time: f64) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1440., 900.))),
            time: Some(time),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            egui::Panel::top("controls")
                .default_size(62.)
                .show(ui, |ui| {
                    scene.ui_toolbar(ui);
                });
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| scene.ui_canvas(ui));
        });
        out.textures_delta.clear();
        out
    }

    #[test]
    fn research_hashes_preserve_independent_edits_and_cameras() {
        let ctx = egui::Context::default();
        let mut scene = ResearchScene::new("#research");
        assert_eq!(scene.active, ExtractionTree);
        assert_eq!(StudioTab::from_hash("#research"), StudioTab::Research);
        frame(&mut scene, &ctx, 0.);
        let tree = &mut scene.diagrams[ExtractionTree as usize];
        let root = tree
            .store
            .graph()
            .nodes
            .values()
            .find(|n| n.branch_parent.is_none())
            .unwrap()
            .id;
        scene.review.fold(tree, root);
        assert!(tree.canvas.engine.view().is_collapsed(root));
        let camera = jellyflow::ViewportTransform::new(CanvasPoint::new(43., 19.), 1.2).unwrap();
        tree.canvas.engine.set_viewport(camera);
        for (i, view) in ResearchArchetype::ALL
            .into_iter()
            .cycle()
            .skip(1)
            .take(5)
            .enumerate()
        {
            let hash = format!("#research/{}", view.slug());
            assert_eq!(StudioTab::from_hash(&hash), StudioTab::Research);
            scene.follow_hash(&hash);
            assert_eq!(scene.active, view);
            frame(&mut scene, &ctx, i as f64 + 1.);
        }
        let tree = &scene.diagrams[ExtractionTree as usize];
        assert!(tree.canvas.engine.view().is_collapsed(root));
        assert_eq!(tree.canvas.engine.viewport(), camera);
    }

    #[test]
    fn all_research_documents_render_and_go_idle() {
        for view in ResearchArchetype::ALL {
            let ctx = egui::Context::default();
            ctx.set_visuals(egui::Visuals::light());
            let mut scene = ResearchScene::new(&format!("#research/{}", view.slug()));
            assert_eq!(scene.active, view);
            for i in 0..5 {
                let out = frame(&mut scene, &ctx, f64::from(i) * 0.25);
                assert!(!out.shapes.is_empty());
                if i == 4 {
                    assert!(
                        out.viewport_output[&egui::ViewportId::ROOT]
                            .repaint_delay
                            .as_secs_f32()
                            > 1.,
                        "{view:?}"
                    );
                }
            }
            let d = &scene.diagrams[view as usize];
            let graph = d.store.graph();
            graph.validate().unwrap();
            assert!(graph.nodes.len() >= 10);
            assert!(d.fit.is_none() && !d.canvas.engine.wake_demand().needs_tick());
            assert!(d.canvas.engine.hit_plan().is_some());
            for n in graph.nodes.values() {
                if let Some(parent) = n.container {
                    assert!(
                        bounds(&graph.nodes[&parent]).contains_rect(bounds(n)),
                        "{}",
                        n.data.title
                    );
                }
            }
        }
    }

    #[test]
    fn shoal_places_pills_outside_argument_cards() {
        let mut scene = ResearchScene::new("#research/argument");
        frame(&mut scene, &egui::Context::default(), 0.);
        let d = &scene.diagrams[ArgumentFlow as usize];
        let graph = d.store.graph();

        let mut pills: Vec<CanvasRect> = vec![];
        for e in graph.edges.values().filter(|e| e.label.is_some()) {
            assert!(matches!(e.route, EdgeRoute::SmoothStep { .. }));
            assert_eq!(e.label_placement, EdgeLabelPlacement::Auto);
            assert!(d.canvas.engine.has_active_derived_route(e.id));
            let pill = d
                .canvas
                .engine
                .hit_plan()
                .unwrap()
                .edge_label_bounds(e.id)
                .unwrap()
                .to_canvas_rect(d.canvas.engine.viewport())
                .unwrap();
            assert!(
                graph
                    .nodes
                    .values()
                    .filter(|n| !n.is_container)
                    .all(|n| !bounds(n).intersects(pill)),
                "{:?}",
                e.label
            );
            assert!(pills.iter().all(|p| !p.intersects(pill)));
            pills.push(pill);
        }
        assert_eq!(pills.len(), 5);
    }

    #[test]
    fn projected_pills_clear_cards_and_hit_the_full_width() {
        for view in [KnowledgeGraph, ArgumentFlow, GenealogyTimeline] {
            let ctx = egui::Context::default();
            let mut scene = ResearchScene::new(&format!("#research/{}", view.slug()));
            frame(&mut scene, &ctx, 0.);
            let d = &scene.diagrams[view as usize];
            let hit = d.canvas.engine.hit_plan().unwrap();
            let mut labels: Vec<jellyflow::ViewRect> = vec![];
            for edge in d.store.graph().edges.values().filter(|e| e.label.is_some()) {
                let rect = hit.edge_label_bounds(edge.id).unwrap();
                let pill = rect.to_canvas_rect(d.canvas.engine.viewport()).unwrap();
                assert!(
                    labels.iter().all(|r| !r.intersects(rect)),
                    "{:?}",
                    edge.label
                );
                labels.push(rect);
                for n in d.store.graph().nodes.values().filter(|n| !n.is_container) {
                    assert!(
                        !bounds(n).intersects(pill),
                        "{:?} on {}",
                        edge.label,
                        n.data.title
                    );
                }
                for x in [2., rect.size.width - 2.] {
                    let point =
                        jellyflow::ViewPoint::new(rect.origin.x + x, rect.center().unwrap().y);
                    assert_eq!(
                        hit.pick(d.canvas.engine.view(), &d.store, point),
                        jellyflow::HitTarget::Edge(edge.id)
                    );
                }
            }
            assert!(!labels.is_empty());
        }
    }

    #[test]
    fn review_preserves_visible_camera_and_escape_restores_folds() {
        let ctx = egui::Context::default();
        let mut scene = ResearchScene::new("#research/tree");
        frame(&mut scene, &ctx, 0.);
        let d = &mut scene.diagrams[ExtractionTree as usize];
        let ids: Vec<_> = d
            .store
            .graph()
            .nodes
            .values()
            .filter(|n| n.kind == "theme")
            .take(2)
            .map(|n| n.id)
            .collect();
        let start = d.canvas.engine.viewport();
        scene.review.reveal(d, ids[0]);
        assert_eq!(start, d.canvas.engine.viewport());
        for &id in &ids {
            scene.review.fold(d, id);
            d.canvas.engine.sync(&d.store);
            assert!(d.canvas.engine.view().is_collapsed(id));
            let child = d
                .store
                .graph()
                .nodes
                .values()
                .find(|n| n.branch_parent == Some(id))
                .unwrap()
                .id;
            scene.review.reveal(d, child);
            assert!(!d.canvas.engine.view().is_collapsed(id));
            assert_eq!(start.zoom, d.canvas.engine.viewport().zoom);
        }
        let key = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut out = ctx.run_ui(
            egui::RawInput {
                events: vec![key],
                ..Default::default()
            },
            |ui| scene.ui_canvas(ui),
        );
        out.textures_delta.clear();
        let d = &scene.diagrams[ExtractionTree as usize];
        assert_eq!(start, d.canvas.engine.viewport());
        assert_eq!(d.canvas.engine.view().selection().nodes, [ids[0]].into());
        assert!(
            ids.into_iter()
                .all(|id| d.canvas.engine.view().is_collapsed(id))
        );
    }

    #[test]
    fn filters_emphasize_subgraphs_without_document_edits() {
        for view in [KnowledgeGraph, GenealogyTimeline] {
            let ctx = egui::Context::default();
            let mut scene = ResearchScene::new(&format!("#research/{}", view.slug()));
            frame(&mut scene, &ctx, 0.);
            let rev = scene.diagrams[view as usize].store.revisions();
            for (i, index) in [1, 2, 0].into_iter().enumerate() {
                scene.diagrams[view as usize].set_filter(index);
                frame(&mut scene, &ctx, i as f64 + 1.);
                let d = &scene.diagrams[view as usize];
                let v = d.canvas.engine.view();
                assert_eq!(v.emphasis_mode(), &d.filters[index].1);
                assert_eq!(d.store.revisions(), rev);
                let reach = v.resolve_emphasis(&d.store);
                assert_eq!(reach.is_some(), index != 0);
                if let Some(reach) = reach {
                    assert!(!reach.edges.is_empty());
                    assert!(reach.nodes.len() < d.store.graph().nodes.len());
                }
            }
        }
    }
}
