mod drop;
mod editing;

#[cfg(test)]
mod parity;

use std::collections::BTreeSet;

use egui::{
    Align2, Color32, Context, FontId, Key, Order, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    TextEdit, Ui, pos2, vec2,
};
use jellyflow::{
    ApplyOutcome, BranchLayoutMode, BranchSide, CanvasEvent, CanvasPoint, CanvasProfile,
    CanvasSize, CanvasView, ChangeBatch, ContextMenuRequest, DropCommitOutcome, DropIntent,
    DropMergeMode, DropPreview, DropRequest, Edge, EdgeKind, EdgeRoute, EmphasisMode, Graph,
    GraphPolicy, GraphStore, HitTarget, Node, NodeEmphasis, NodeId, NodeLod, NodeSizing,
    StructuralConnectorMode, ViewSize, ViewportBookmark, ViewportTransition,
};
use jellyflow_egui::{
    CanvasAppearance, CanvasTheme, EdgeStyle, EdgeStyleTarget, ExternalDragPayload,
    FlowCanvasCallbacks, FlowCanvasResponse, FlowCanvasState, GridStyle, MiniMapNodeStyle,
    MiniMapNodeTarget, MiniMapPlacement, NodeRenderContext, ScreenOverlay, SelectionOverlayContext,
};
use jellyflow_layout::{
    ContainerFitMode, ContainerFitOptions, GroupPadding, LayoutAlgorithm, LayoutApplyOptions,
    LayoutGeometry, LayoutRequest, LayoutScope, LayoutScratch, LayoutSpacing, ShoalOptions, layout,
};
use jellyflow_mindmap::{
    CollectorTarget, MindmapCommand, MindmapPolicy, apply_mindmap_command, plan_ghost_slot,
};

use self::drop::{EXCERPT, commit_drop};

type StudyGraph = Graph<StudyCard, String, ()>;
type StudyStore = GraphStore<StudyCard, String, ()>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudyAccent {
    Indigo,
    Cyan,
    Amber,
    Emerald,
    Violet,
    Rose,
}

impl StudyAccent {
    pub fn color(self, dark: bool) -> Color32 {
        match (self, dark) {
            (Self::Indigo, false) => Color32::from_rgb(56, 86, 214),
            (Self::Indigo, true) => Color32::from_rgb(122, 152, 255),
            (Self::Cyan, false) => Color32::from_rgb(14, 134, 174),
            (Self::Cyan, true) => Color32::from_rgb(76, 198, 236),
            (Self::Amber, false) => Color32::from_rgb(202, 114, 16),
            (Self::Amber, true) => Color32::from_rgb(246, 178, 78),
            (Self::Emerald, false) => Color32::from_rgb(18, 146, 102),
            (Self::Emerald, true) => Color32::from_rgb(76, 214, 156),
            (Self::Violet, false) => Color32::from_rgb(134, 62, 214),
            (Self::Violet, true) => Color32::from_rgb(186, 132, 255),
            (Self::Rose, false) => Color32::from_rgb(208, 48, 96),
            (Self::Rose, true) => Color32::from_rgb(250, 118, 152),
        }
    }

    pub fn tint(self, dark: bool) -> Color32 {
        let c = self.color(dark);
        if dark {
            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 36)
        } else {
            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 26)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StudyCard {
    pub title: String,
    pub citation: String,
    pub excerpt: String,
    pub tags: Vec<String>,
    pub accent: StudyAccent,
    pub is_frame: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudyLayoutMode {
    Bilateral,
    Right,
    Outline,
    Shoal,
}

impl StudyCard {
    fn excerpt(number: u32) -> Node<Self> {
        const ACCENTS: [StudyAccent; 6] = [
            StudyAccent::Cyan,
            StudyAccent::Emerald,
            StudyAccent::Amber,
            StudyAccent::Violet,
            StudyAccent::Rose,
            StudyAccent::Indigo,
        ];
        Node::new(
            "card",
            CanvasPoint::default(),
            Self {
                title: format!("Study Note #{number}"),
                citation: "Reading".into(),
                excerpt: String::new(),
                tags: vec!["Note".into()],
                accent: ACCENTS[number as usize % ACCENTS.len()],
                is_frame: false,
            },
        )
        .with_sizing(NodeSizing::fixed_width(220.0))
    }
}

impl StudyLayoutMode {
    fn policy(self) -> MindmapPolicy {
        let mut policy = MindmapPolicy::default();
        policy.default_layout = match self {
            Self::Bilateral => BranchLayoutMode::Bilateral,
            Self::Outline => BranchLayoutMode::IndentOutline,
            Self::Right | Self::Shoal => BranchLayoutMode::Right,
        };
        policy.default_card_size = CanvasSize::new(240.0, 136.0);
        let (nodesep, ranksep) = if self == Self::Outline {
            (22.0, 52.0)
        } else {
            (28.0, 68.0)
        };
        policy.spacing = LayoutSpacing {
            nodesep,
            ranksep,
            edgesep: 22.0,
        };
        policy.container_fit = Some(ContainerFitOptions::new(
            ContainerFitMode::ExpandOnly,
            GroupPadding::default(),
        ));
        policy
    }
}

pub struct StudyScene {
    pub store: StudyStore,
    pub canvas: FlowCanvasState,
    pub dark: bool,
    pub layout_mode: StudyLayoutMode,
    pub search_query: String,
    pub active_tag: Option<String>,
    pub bookmarks: Vec<ViewportBookmark>,
    pub status: String,
    rename_draft: String,
    rename_needs_focus: bool,
    context_menu: Option<(ContextMenuRequest, Pos2)>,
    settle_pass: u8,
    spawn_counter: u32,
    collector: Option<CollectorTarget>,
    ime_active: bool,
    layout_scratch: LayoutScratch,
}

impl StudyScene {
    pub fn new(dark: bool) -> Self {
        let mut store = build_seed_study_store();
        let _ = apply_mindmap_layout(&mut store, None, StudyLayoutMode::Bilateral);
        store.clear_history();

        let appearance = CanvasAppearance::default()
            .with_theme(if dark {
                CanvasTheme::dark()
            } else {
                CanvasTheme::light()
            })
            .with_grid(GridStyle::Dots)
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_size(vec2(160.0, 102.0));

        let mut profile = CanvasProfile::mindmap();
        profile.scene.structural_connectors = StructuralConnectorMode::DerivedFromBranchHierarchy {
            route: EdgeRoute::fork_spine(),
        };
        profile.drop.merge_mode = DropMergeMode::AltOnly;
        profile.scene.compact_zoom = Some(0.45);
        profile.scene.overview_zoom = Some(0.24);
        profile.scene.include_unmeasured_offscreen = true;
        let canvas = FlowCanvasState::new(profile)
            .with_context_menu(true)
            .with_appearance(appearance);

        Self {
            store,
            canvas,
            dark,
            layout_mode: StudyLayoutMode::Bilateral,
            search_query: String::new(),
            active_tag: None,
            bookmarks: Vec::new(),
            status: "Enter adds a sibling, Tab adds a child, Shift+Tab outdents. F2 renames a card. Alt-drop to merge.".to_owned(),
            rename_draft: String::new(),
            rename_needs_focus: false,
            context_menu: None,
            settle_pass: 0,
            spawn_counter: 0,
            collector: None,
            ime_active: false,
            layout_scratch: LayoutScratch::default(),
        }
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
        self.canvas.appearance.theme = if dark {
            CanvasTheme::dark()
        } else {
            CanvasTheme::light()
        };
    }

    fn refresh_emphasis(&mut self) {
        let q = self.search_query.trim().to_ascii_lowercase();
        if q.is_empty() && self.active_tag.is_none() {
            self.canvas.set_emphasis_mode(EmphasisMode::None);
            return;
        }
        let mut matched = BTreeSet::new();
        for (&id, node) in &self.store.graph().nodes {
            let tag_ok = self
                .active_tag
                .as_ref()
                .is_none_or(|t| node.data.tags.iter().any(|nt| nt == t));
            let text_ok = q.is_empty()
                || node.data.title.to_ascii_lowercase().contains(&q)
                || node.data.excerpt.to_ascii_lowercase().contains(&q)
                || node
                    .data
                    .tags
                    .iter()
                    .any(|t| t.to_ascii_lowercase().contains(&q));
            if tag_ok && text_ok {
                matched.insert(id);
            }
        }
        self.canvas
            .set_emphasis_mode(EmphasisMode::custom_nodes(matched));
    }

    pub(crate) fn apply_layout(&mut self, mode: StudyLayoutMode) {
        self.layout_mode = mode;
        let mut profile = *self.canvas.engine.profile();
        profile.drop.orientation = mode.policy().default_layout;
        self.canvas.engine.set_profile(profile);
        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        if apply_mindmap_layout(&mut self.store, Some(self.canvas.engine.view()), mode) {
            self.canvas.engine.sync(&self.store);
            self.canvas
                .animate_layout_from_rect_snapshot(&before, &self.store);
            let _ = self
                .canvas
                .fit_view(&self.store, 48.0, Some(ViewportTransition::millis(220)));
            self.status = format!("Applied {mode:?} layout.");
        }
        self.refresh_fold_layout();
    }

    fn start_rename(&mut self, node: NodeId) {
        if let Some(n) = self.store.graph().nodes.get(&node)
            && !n.data.is_frame
            && !n.is_container
            && self.lod() == NodeLod::Full
        {
            self.rename_draft = n.data.title.clone();
            self.rename_needs_focus = true;
            self.canvas.set_editing_node(Some(node));
        }
    }

    fn commit_rename(&mut self, commit: bool) {
        if let Some(node) = self.canvas.editing_node() {
            if commit {
                let next = self.rename_draft.trim().to_owned();
                if !next.is_empty()
                    && let Some(n) = self.store.graph().nodes.get(&node)
                    && n.data.title != next
                {
                    let _ = self.store.update_node_data(node, |d| d.title = next);
                    self.status = "Renamed card in 1 atomic Undo step.".to_owned();
                }
            }
            self.canvas.set_editing_node(None);
            self.rename_needs_focus = false;
        }
    }

    fn lod(&self) -> NodeLod {
        self.canvas
            .engine
            .profile()
            .scene
            .layout_options(ViewSize::default())
            .resolve_lod(self.canvas.engine.viewport().zoom)
    }

    pub fn ui_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (label, mode) in [
                ("Bilateral", StudyLayoutMode::Bilateral),
                ("Right", StudyLayoutMode::Right),
                ("Outline", StudyLayoutMode::Outline),
                ("Shoal DAG", StudyLayoutMode::Shoal),
            ] {
                if ui
                    .selectable_label(self.layout_mode == mode, label)
                    .clicked()
                {
                    self.apply_layout(mode);
                }
            }
            ui.separator();
            let card_resp = ui
                .add(egui::Button::new("+ Card").sense(Sense::click_and_drag()))
                .on_hover_text(
                    "Click to collect reading notes under the selected topic, or drag to place a note",
                );
            if card_resp.drag_started() {
                self.canvas.begin_external_drag(ExternalDragPayload::new(
                    EXCERPT,
                    "Reading note",
                ));
            } else if card_resp.clicked() {
                self.spawn_quick_card();
            }
            if ui.button("Undo").clicked() && self.store.undo() {
                self.canvas.engine.sync(&self.store);
                self.refresh_fold_layout();
                self.status = "Undo".to_owned();
            }
            if ui.button("Redo").clicked() && self.store.redo() {
                self.canvas.engine.sync(&self.store);
                self.refresh_fold_layout();
                self.status = "Redo".to_owned();
            }
            if ui.button("Fit").clicked() {
                let _ =
                    self.canvas
                        .fit_view(&self.store, 48.0, Some(ViewportTransition::millis(220)));
            }
            ui.add_enabled_ui(self.canvas.can_navigate_back(), |ui| {
                if ui
                    .button("Back")
                    .on_hover_text("Camera Back (Alt+Left)")
                    .clicked()
                {
                    self.canvas
                        .navigate_back(Some(ViewportTransition::millis(220)));
                }
            });
            ui.add_enabled_ui(self.canvas.can_navigate_forward(), |ui| {
                if ui
                    .button("Forward")
                    .on_hover_text("Camera Forward (Alt+Right)")
                    .clicked()
                {
                    self.canvas
                        .navigate_forward(Some(ViewportTransition::millis(220)));
                }
            });
            if ui.button("+ Bookmark").clicked() {
                let idx = self.bookmarks.len() + 1;
                let bm = self.canvas.capture_bookmark(format!("View {idx}"));
                self.bookmarks.push(bm);
                self.status = format!("Saved camera bookmark View {idx}.");
            }
            if let Some(bm) = self.bookmarks.last().cloned()
                && ui.button(format!("Jump {}", bm.name)).clicked()
            {
                self.canvas.restore_bookmark(
                    &self.store,
                    &bm,
                    Some(ViewportTransition::millis(220)),
                );
            }
            ui.separator();
            ui.label("Search:");
            let resp = ui.add(
                TextEdit::singleline(&mut self.search_query)
                    .desired_width(130.0)
                    .hint_text("Filter cards…"),
            );
            if resp.changed() {
                self.refresh_emphasis();
            }
            if (!self.search_query.is_empty() || self.active_tag.is_some())
                && ui.button("Clear").clicked()
            {
                self.search_query.clear();
                self.active_tag = None;
                self.refresh_emphasis();
            }
            ui.separator();
            let zoom_pct = (self.canvas.engine.viewport().zoom * 100.0).round() as i32;
            ui.label(
                RichText::new(format!(
                    "{:?} · {zoom_pct}%",
                    self.lod()
                ))
                .monospace()
                .weak(),
            );
        });
    }

    pub fn ui_canvas(&mut self, ctx: &Context, ui: &mut Ui) {
        self.render_canvas(ctx, ui);
    }

    fn render_canvas(&mut self, ctx: &Context, ui: &mut Ui) -> FlowCanvasResponse {
        let composing = self.handle_keys(ctx, ui.next_auto_id());
        let dark = self.dark;
        let active_tag = self.active_tag.clone();
        let mut clicked_tag: Option<String> = None;
        let mut clicked_fold: Option<NodeId> = None;
        let mut rename_commit: Option<bool> = None;
        let mut editor_mounted = false;
        let mut overlay_action: Option<StudyOverlayAction> = None;
        let mut rename_draft = self.rename_draft.clone();
        let mut rename_needs_focus = self.rename_needs_focus;

        let mut draw_node = |ui: &mut Ui, store: &StudyStore, nc: &mut NodeRenderContext<'_>| {
            let Some(node) = store.graph().nodes.get(&nc.item.id) else {
                return;
            };
            let card = &node.data;
            nc.set_accessible_label(if card.citation.is_empty() {
                card.title.clone()
            } else {
                format!("{} ({})", card.title, card.citation)
            });
            let accent = card.accent.color(dark);
            let zoom = nc.zoom;
            let dimmed = nc.emphasis() == NodeEmphasis::Dimmed && !nc.item.selected;
            let alpha = if nc.is_editing() {
                1.0
            } else if dimmed {
                0.36
            } else if nc.is_muted() {
                0.48
            } else {
                1.0
            };

            if card.is_frame || nc.item.is_container {
                let size = vec2(
                    nc.item.screen_size.width.max(60.0),
                    nc.item.screen_size.height.max(40.0),
                );
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let fill = card.accent.tint(dark).gamma_multiply(alpha);
                let stroke = Stroke::new(
                    if nc.item.selected { 2.0 } else { 1.0 },
                    accent.gamma_multiply(alpha * 0.72),
                );
                ui.painter().rect(
                    rect,
                    (12.0 * zoom).clamp(4.0, 16.0) as u8,
                    fill,
                    stroke,
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    rect.left_top() + vec2(12.0 * zoom, 10.0 * zoom),
                    Align2::LEFT_TOP,
                    &card.title,
                    FontId::proportional((12.0 * zoom).max(7.0)),
                    accent.gamma_multiply(alpha),
                );
                return;
            }

            let surface = if dark {
                Color32::from_rgb(33, 37, 48)
            } else {
                Color32::from_rgb(255, 255, 255)
            }
            .gamma_multiply(alpha);
            let text_col = if dark {
                Color32::from_rgb(232, 237, 246)
            } else {
                Color32::from_rgb(30, 38, 52)
            }
            .gamma_multiply(alpha);
            let muted_col = if dark {
                Color32::from_rgb(164, 174, 192)
            } else {
                Color32::from_rgb(92, 104, 124)
            }
            .gamma_multiply(alpha);
            let border_col = if nc.item.selected {
                Color32::from_rgb(66, 152, 252)
            } else if nc.item.hovered {
                accent
            } else if dark {
                Color32::from_rgb(60, 67, 84)
            } else {
                Color32::from_rgb(214, 220, 232)
            }
            .gamma_multiply(alpha);

            match nc.item.lod {
                NodeLod::Overview => {
                    let size = vec2(
                        nc.item.screen_size.width.max(10.0),
                        nc.item.screen_size.height.max(8.0),
                    );
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter()
                        .rect_filled(rect, 3, accent.gamma_multiply(alpha * 0.9));
                }
                NodeLod::Compact => {
                    let size = vec2(
                        nc.item.screen_size.width.max(40.0),
                        nc.item.screen_size.height.max(18.0),
                    );
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter().rect(
                        rect,
                        5,
                        surface,
                        Stroke::new(if nc.item.selected { 1.8 } else { 1.0 }, border_col),
                        StrokeKind::Inside,
                    );
                    // Inset rounded pill stripe stays cleanly inside compact card rounded corners.
                    let pill = Rect::from_min_size(
                        rect.left_top() + vec2(4.0, rect.height() * 0.2),
                        vec2(3.0, (rect.height() * 0.6).max(4.0)),
                    );
                    ui.painter()
                        .rect_filled(pill, 2, accent.gamma_multiply(alpha));
                    ui.painter().text(
                        pos2(rect.left() + 11.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        &card.title,
                        FontId::proportional((rect.height() * 0.34).clamp(7.0, 10.5)),
                        text_col,
                    );
                }
                NodeLod::Full => {
                    let w = nc.item.screen_size.width.max(120.0 * zoom);
                    let pad = (10.0 * zoom).max(3.0);
                    let radius = (9.0 * zoom).clamp(3.0, 14.0) as u8;
                    let frame_resp = egui::Frame::new()
                        .fill(surface)
                        .stroke(Stroke::new(
                            if nc.item.selected { 2.0 } else { 1.0 },
                            border_col,
                        ))
                        .corner_radius(radius)
                        .inner_margin(pad)
                        .show(ui, |ui| {
                            ui.set_width((w - pad * 2.0).max(40.0));
                            // Inset rounded accent pill (zero corner bleed).
                            let (bar_rect, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), (3.5 * zoom).max(2.0)),
                                Sense::hover(),
                            );
                            ui.painter()
                                .rect_filled(bar_rect, 2, accent.gamma_multiply(alpha));
                            ui.add_space((4.0 * zoom).max(1.5));

                            if nc.is_editing() {
                                let edit = ui.add(
                                    TextEdit::singleline(&mut rename_draft)
                                        .font(FontId::proportional((12.5 * zoom).max(10.0)))
                                        .desired_width(ui.available_width()),
                                );
                                nc.nodrag_response(&edit);
                                if !ui.is_sizing_pass() {
                                    editor_mounted = true;
                                    if rename_needs_focus {
                                        edit.request_focus();
                                        rename_needs_focus = false;
                                    } else if edit.lost_focus() && !composing {
                                        rename_commit =
                                            Some(ui.input(|i| i.key_pressed(Key::Enter)));
                                    }
                                }
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    nc.label(
                                        ui,
                                        RichText::new(&card.title)
                                            .size((12.5 * zoom).max(5.5))
                                            .strong()
                                            .color(text_col),
                                    );
                                    if !card.citation.is_empty() {
                                        nc.label(
                                            ui,
                                            RichText::new(&card.citation)
                                                .size((9.0 * zoom).max(4.5))
                                                .color(accent.gamma_multiply(alpha)),
                                        );
                                    }
                                });
                            }

                            if !card.excerpt.is_empty() {
                                ui.add_space((3.0 * zoom).max(1.0));
                                egui::Frame::new()
                                    .fill(card.accent.tint(dark).gamma_multiply(alpha))
                                    .corner_radius((5.0 * zoom).clamp(2.0, 8.0) as u8)
                                    .inner_margin((6.0 * zoom).max(2.0))
                                    .show(ui, |ui| {
                                        nc.selectable_text(
                                            ui,
                                            RichText::new(&card.excerpt)
                                                .size((10.5 * zoom).max(4.5))
                                                .color(muted_col),
                                        );
                                    });
                            }

                            ui.add_space((4.0 * zoom).max(1.5));
                            ui.horizontal_wrapped(|ui| {
                                if nc.is_muted() {
                                    nc.label(
                                        ui,
                                        RichText::new("MUTED")
                                            .size((8.5 * zoom).max(5.0))
                                            .strong()
                                            .color(Color32::from_rgb(245, 170, 68)),
                                    );
                                }
                                if nc.is_locked() {
                                    nc.label(
                                        ui,
                                        RichText::new("LOCKED")
                                            .size((8.5 * zoom).max(5.0))
                                            .strong()
                                            .color(Color32::from_rgb(122, 166, 255)),
                                    );
                                }
                                for tag in &card.tags {
                                    let is_on = active_tag.as_deref() == Some(tag.as_str());
                                    let btn = egui::Button::new(
                                        RichText::new(format!("#{tag}"))
                                            .size((9.0 * zoom).max(5.0))
                                            .color(if is_on { Color32::WHITE } else { muted_col }),
                                    )
                                    .fill(if is_on {
                                        accent
                                    } else if dark {
                                        Color32::from_rgb(46, 52, 66)
                                    } else {
                                        Color32::from_rgb(236, 240, 248)
                                    });
                                    let tag_resp = ui.add(btn);
                                    nc.nodrag_response(&tag_resp);
                                    if tag_resp.clicked() {
                                        clicked_tag = Some(tag.clone());
                                    }
                                }
                                if nc.item.collapsed_descendant_count > 0
                                    || nc.has_branch_children()
                                {
                                    let collapsed = nc.item.collapsed_descendant_count > 0;
                                    let label = if collapsed {
                                        format!("+{} folded", nc.item.collapsed_descendant_count)
                                    } else {
                                        "− Fold".to_owned()
                                    };
                                    let fold_btn = egui::Button::new(
                                        RichText::new(label).size((9.0 * zoom).max(5.0)).color(
                                            if collapsed { Color32::WHITE } else { muted_col },
                                        ),
                                    )
                                    .fill(if collapsed {
                                        accent
                                    } else if dark {
                                        Color32::from_rgb(46, 52, 66)
                                    } else {
                                        Color32::from_rgb(236, 240, 248)
                                    });
                                    let fold_resp = ui.add(fold_btn);
                                    nc.nodrag_response(&fold_resp);
                                    if fold_resp.clicked() {
                                        clicked_fold = Some(nc.item.id);
                                    }
                                }
                            });
                        });
                    let _ = frame_resp;
                }
            }
        };

        let mut edge_style = |store: &StudyStore, target: EdgeStyleTarget| match target {
            EdgeStyleTarget::Edge {
                root_branch,
                branch_depth,
                ..
            } if target.is_derived_structural() => {
                let accent = root_branch
                    .and_then(|id| store.graph().nodes.get(&id))
                    .map_or(StudyAccent::Indigo, |node| node.data.accent);
                EdgeStyle::default()
                    .with_color(accent.color(dark))
                    .with_width((3.6 - 0.55 * f32::from(branch_depth)).max(1.2))
            }
            EdgeStyleTarget::Edge {
                kind: EdgeKind::Reference,
                ..
            } => EdgeStyle::default()
                .with_color(StudyAccent::Violet.color(dark))
                .with_dash(6.0, 5.0)
                .with_width(1.9),
            _ => EdgeStyle::default().with_width(2.0),
        };

        let mut minimap_style = |store: &StudyStore, target: MiniMapNodeTarget| {
            let col = store
                .graph()
                .nodes
                .get(&target.node)
                .map(|n| n.data.accent.color(dark));
            match col {
                Some(c) => MiniMapNodeStyle::default().with_fill(c),
                None => MiniMapNodeStyle::default(),
            }
        };

        let mut sel_overlay = |ui: &mut Ui, store: &StudyStore, sc: SelectionOverlayContext| {
            let nodes = sc.selected_nodes;
            let any_muted = nodes
                .iter()
                .any(|id| store.graph().nodes.get(id).is_some_and(|n| n.muted));
            let any_locked = nodes.iter().any(|id| {
                store
                    .graph()
                    .nodes
                    .get(id)
                    .is_some_and(|n| n.draggable == Some(false))
            });
            egui::Frame::new()
                .fill(if dark {
                    Color32::from_rgb(26, 30, 40)
                } else {
                    Color32::from_rgb(255, 255, 255)
                })
                .stroke(Stroke::new(1.0, Color32::from_rgb(90, 110, 150)))
                .corner_radius(7)
                .inner_margin(4.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button(if any_muted { "Unmute" } else { "Mute" })
                            .clicked()
                        {
                            overlay_action =
                                Some(StudyOverlayAction::Mute(nodes.clone(), !any_muted));
                        }
                        if ui
                            .small_button(if any_locked { "Unlock" } else { "Lock" })
                            .clicked()
                        {
                            overlay_action =
                                Some(StudyOverlayAction::Lock(nodes.clone(), !any_locked));
                        }
                        if nodes.len() == 1 && ui.small_button("Rename").clicked() {
                            overlay_action = Some(StudyOverlayAction::Rename(nodes[0]));
                        }
                        if nodes.len() == 1 && ui.small_button("Fold").clicked() {
                            overlay_action = Some(StudyOverlayAction::Fold(nodes[0]));
                        }
                    });
                });
        };

        let mut callbacks = FlowCanvasCallbacks::new(&mut draw_node);
        callbacks.edge_style = Some(&mut edge_style);
        callbacks.minimap_style = Some(&mut minimap_style);
        callbacks.selection_overlay = Some(ScreenOverlay::new(vec2(230.0, 30.0), &mut sel_overlay));

        let release = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
        let before = release.then(|| self.canvas.capture_layout_rect_snapshot(&self.store));
        let geometry = if release {
            LayoutGeometry::sizes_from_view(self.canvas.engine.view())
        } else {
            LayoutGeometry::default()
        };
        let policy = self.layout_mode.policy();
        let mut added = None;
        let mut handler = |store: &mut StudyStore, request: DropRequest| {
            let external = request.external_payload_id.is_some();
            let outcome = commit_drop(store, &policy, &geometry, request, self.spawn_counter + 1);
            if external && let DropCommitOutcome::Committed { receipt, .. } = &outcome {
                self.spawn_counter += 1;
                added = receipt.delta.added_nodes.first().copied();
            }
            outcome
        };
        let mut preview =
            |store: &StudyStore, view: &CanvasView, drop: &DropPreview, roots: &[NodeId]| {
                plan_ghost_slot(store, view, &policy, drop, roots, &mut self.layout_scratch)
            };
        callbacks
            .on_drop_handler(&mut handler)
            .on_drag_preview(&mut preview);
        let resp = self.canvas.show(ui, &mut self.store, &mut callbacks);
        if let Some(id) = added {
            self.canvas.select_node(&self.store, Some(id));
            self.status = "Added a reading note.".into();
        }
        self.rename_draft = rename_draft;
        self.rename_needs_focus = rename_needs_focus;

        if self.settle_pass < 2 && resp.response.rect.width() > 64.0 {
            if self.settle_pass == 1 {
                // Re-run layout once frame-0 canonical card heights have been measured into the view.
                if !self.store.can_undo()
                    && !self.store.can_redo()
                    && apply_mindmap_layout(
                        &mut self.store,
                        Some(self.canvas.engine.view()),
                        self.layout_mode,
                    )
                {
                    self.store.clear_history();
                    self.canvas.engine.sync(&self.store);
                }
                let _ = self.canvas.fit_view(&self.store, 46.0, None);
            }
            self.settle_pass += 1;
            ctx.request_repaint();
        }

        if let Some(commit) = rename_commit {
            self.commit_rename(commit);
            if commit || ctx.input(|i| i.key_pressed(Key::Escape)) {
                resp.response.request_focus();
            }
            ctx.request_repaint();
        } else if !editor_mounted && self.canvas.editing_node().is_some() {
            self.commit_rename(false);
        }
        if let Some(tag) = clicked_tag {
            self.active_tag = if self.active_tag.as_deref() == Some(tag.as_str()) {
                None
            } else {
                Some(tag)
            };
            self.refresh_emphasis();
        }
        if let Some(nid) = clicked_fold {
            self.toggle_fold(nid);
        }
        if let Some(action) = overlay_action {
            match action {
                StudyOverlayAction::Mute(nodes, muted) => {
                    self.canvas
                        .engine
                        .set_nodes_muted(&mut self.store, nodes, muted);
                }
                StudyOverlayAction::Lock(nodes, locked) => {
                    self.canvas
                        .engine
                        .set_nodes_locked(&mut self.store, nodes, locked);
                }
                StudyOverlayAction::Rename(node) => self.start_rename(node),
                StudyOverlayAction::Fold(node) => {
                    self.toggle_fold(node);
                }
            }
        }
        for event in &resp.events {
            match event {
                CanvasEvent::EditRequested(node) | CanvasEvent::NodeDoubleClicked { node, .. } => {
                    self.start_rename(*node);
                    ctx.request_repaint();
                }
                CanvasEvent::DropCommitted { preview, .. } => {
                    if matches!(
                        preview.intent,
                        DropIntent::AsChild { .. }
                            | DropIntent::InsertSibling { .. }
                            | DropIntent::MergeInto { .. }
                    ) && let Some(before) = &before
                    {
                        self.canvas
                            .animate_layout_from_rect_snapshot(before, &self.store);
                        ctx.request_repaint();
                    }
                    if let DropIntent::MergeInto { target } = preview.intent {
                        self.canvas.select_node(&self.store, Some(target));
                    }
                }
                CanvasEvent::MutationRejected(error) => self.status = error.to_string(),
                _ => {}
            }
        }
        if resp.changed
            || resp.events.iter().any(|event| {
                matches!(
                    event,
                    CanvasEvent::NodeFoldToggled { .. } | CanvasEvent::FocusRootChanged { .. }
                )
            })
        {
            self.refresh_fold_layout();
        }
        if self.canvas.is_content_offscreen(&self.store) {
            let center = pos2(
                resp.response.rect.center().x,
                resp.response.rect.top() + 18.0,
            );
            let clicked = egui::Area::new(ui.make_persistent_id("study-back-to-content"))
                .order(Order::Foreground)
                .fixed_pos(center)
                .pivot(Align2::CENTER_TOP)
                .constrain_to(resp.response.rect)
                .show(ctx, |ui| {
                    ui.add(egui::Button::new("Back to content").corner_radius(14))
                        .clicked()
                })
                .inner;
            if clicked
                && self
                    .canvas
                    .back_to_content(&self.store, 46.0, Some(ViewportTransition::FAST))
            {
                ctx.request_repaint();
            }
        }
        if let Some(menu) = resp.context_menu() {
            let pos = resp.response.rect.min + vec2(menu.view_pos.x, menu.view_pos.y);
            self.context_menu = Some((menu, pos));
        }

        // Right-click context menu popup.
        if let Some((menu, pos)) = self.context_menu {
            let mut close = false;
            egui::Area::new(ui.make_persistent_id("study-context-menu"))
                .order(Order::Foreground)
                .fixed_pos(pos)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(150.0);
                        match menu.target {
                            HitTarget::Node(nid)
                            | HitTarget::Resize(nid, _)
                            | HitTarget::Connect(nid, _) => {
                                if ui.button("Rename (F2)").clicked() {
                                    self.start_rename(nid);
                                    close = true;
                                }
                                if ui.button("Toggle Fold (F)").clicked() {
                                    self.toggle_fold(nid);
                                    close = true;
                                }
                                if ui.button("Focus Subtree").clicked() {
                                    self.canvas.set_focus_root(&self.store, Some(nid));
                                    self.refresh_fold_layout();
                                    let _ = self.canvas.fit_view(
                                        &self.store,
                                        48.0,
                                        Some(ViewportTransition::millis(220)),
                                    );
                                    close = true;
                                }
                                if ui.button("Exit Focus").clicked() {
                                    self.canvas.set_focus_root(&self.store, None);
                                    self.refresh_fold_layout();
                                    close = true;
                                }
                            }
                            _ => {
                                if ui.button("Add Study Card Here").clicked() {
                                    let node = Node::new(
                                        "note",
                                        menu.canvas_pos,
                                        StudyCard {
                                            title: "New Synthesis Card".to_owned(),
                                            citation: "Draft".to_owned(),
                                            excerpt:
                                                "Double-click or press F2 to rename this card."
                                                    .to_owned(),
                                            tags: vec!["Note".to_owned()],
                                            accent: StudyAccent::Cyan,
                                            is_frame: false,
                                        },
                                    )
                                    .with_sizing(NodeSizing::fixed_width(220.0));
                                    let _ = self.store.add_node(node);
                                    self.canvas.engine.sync(&self.store);
                                    close = true;
                                }
                                if ui.button("Fit View").clicked() {
                                    let _ = self.canvas.fit_view(
                                        &self.store,
                                        48.0,
                                        Some(ViewportTransition::millis(220)),
                                    );
                                    close = true;
                                }
                            }
                        }
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                });
            if close || ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.context_menu = None;
            }
        }
        resp
    }
}

enum StudyOverlayAction {
    Mute(Vec<NodeId>, bool),
    Lock(Vec<NodeId>, bool),
    Rename(NodeId),
    Fold(NodeId),
}

fn build_seed_study_store() -> StudyStore {
    let mut graph = StudyGraph::new();

    let add_card = |g: &mut StudyGraph,
                    parent: Option<NodeId>,
                    side: BranchSide,
                    order: i64,
                    width: f32,
                    _est_h: f32,
                    card: StudyCard|
     -> NodeId {
        let mut n = Node::new("card", CanvasPoint::default(), card)
            .with_sizing(NodeSizing::fixed_width(width));
        n.branch_parent = parent;
        n.branch_side = side;
        n.sibling_order = order;
        g.add_node(n)
    };

    let root = add_card(
        &mut graph,
        None,
        BranchSide::Right,
        0,
        240.0,
        104.0,
        StudyCard {
            title: "Spatial Knowledge Engine".to_owned(),
            citation: "v0.7".to_owned(),
            excerpt: "Tri-axis mindmap + spatial frames + renderer-agnostic zero-lag canvas."
                .to_owned(),
            tags: vec!["Core".to_owned()],
            accent: StudyAccent::Indigo,
            is_frame: false,
        },
    );

    let left_branch = add_card(
        &mut graph,
        Some(root),
        BranchSide::Left,
        0,
        235.0,
        106.0,
        StudyCard {
            title: "Tri-Axis Topology".to_owned(),
            citation: "ADR-0001".to_owned(),
            excerpt:
                "Ordered branches, spatial containers, and reference cross-links stay orthogonal."
                    .to_owned(),
            tags: vec!["Topology".to_owned()],
            accent: StudyAccent::Cyan,
            is_frame: false,
        },
    );

    let _l1 = add_card(
        &mut graph,
        Some(left_branch),
        BranchSide::Left,
        0,
        245.0,
        118.0,
        StudyCard {
            title: "Drop-Zone Arbitration".to_owned(),
            citation: "p. 4".to_owned(),
            excerpt:
                "Edge bands insert siblings, outer flanks attach children, centers merge cards."
                    .to_owned(),
            tags: vec!["DnD".to_owned(), "UX".to_owned()],
            accent: StudyAccent::Cyan,
            is_frame: false,
        },
    );
    let l2 = add_card(
        &mut graph,
        Some(left_branch),
        BranchSide::Left,
        1,
        245.0,
        118.0,
        StudyCard {
            title: "Card Synthesis & Undo".to_owned(),
            citation: "p. 5".to_owned(),
            excerpt: "Atomic delta transactions keep multi-card edits reversible in one Undo step."
                .to_owned(),
            tags: vec!["Undo".to_owned()],
            accent: StudyAccent::Amber,
            is_frame: false,
        },
    );

    let right_top = add_card(
        &mut graph,
        Some(root),
        BranchSide::Right,
        1,
        235.0,
        106.0,
        StudyCard {
            title: "FlexTree & Semantic LOD".to_owned(),
            citation: "ADR-0002".to_owned(),
            excerpt: "O(N) contour-threaded variable-height packing + 3-tier LOD protection."
                .to_owned(),
            tags: vec!["Layout".to_owned(), "LOD".to_owned()],
            accent: StudyAccent::Emerald,
            is_frame: false,
        },
    );
    let _r1 = add_card(
        &mut graph,
        Some(right_top),
        BranchSide::Right,
        0,
        245.0,
        116.0,
        StudyCard {
            title: "Non-Layered FlexTree".to_owned(),
            citation: "p. 8".to_owned(),
            excerpt: "Packs compact pills beside tall excerpts in linear O(N) time with anchor stability."
                .to_owned(),
            tags: vec!["FlexTree".to_owned()],
            accent: StudyAccent::Emerald,
            is_frame: false,
        },
    );
    let r2 = add_card(
        &mut graph,
        Some(right_top),
        BranchSide::Right,
        1,
        245.0,
        118.0,
        StudyCard {
            title: "Two-Phase Same-Frame".to_owned(),
            citation: "p. 9".to_owned(),
            excerpt:
                "Flushing card & port bounds before Phase B routes wires with zero 1-frame lag."
                    .to_owned(),
            tags: vec!["ZeroLag".to_owned()],
            accent: StudyAccent::Violet,
            is_frame: false,
        },
    );

    let right_bot = add_card(
        &mut graph,
        Some(root),
        BranchSide::Right,
        2,
        235.0,
        106.0,
        StudyCard {
            title: "Fold, Hoist & Cross-Links".to_owned(),
            citation: "ADR-0003".to_owned(),
            excerpt: "View-local fold + focus hoist proxy cross-links onto collapsed ancestors."
                .to_owned(),
            tags: vec!["Fold".to_owned()],
            accent: StudyAccent::Rose,
            is_frame: false,
        },
    );
    let r3 = add_card(
        &mut graph,
        Some(right_bot),
        BranchSide::Right,
        0,
        245.0,
        118.0,
        StudyCard {
            title: "Proxied Collapse Edges".to_owned(),
            citation: "p. 12".to_owned(),
            excerpt: "Fold the parent branch to watch the violet cross-link reroute live."
                .to_owned(),
            tags: vec!["Fold".to_owned(), "Proxy".to_owned()],
            accent: StudyAccent::Rose,
            is_frame: false,
        },
    );

    // Keep the frame above the root and clear of the first right-facing rank.
    let frame_pos = CanvasPoint::new(-216.0, -280.0);
    let mut frame = Node::new(
        "frame",
        frame_pos,
        StudyCard {
            title: "Synthesis Frame".to_owned(),
            citation: String::new(),
            excerpt: String::new(),
            tags: Vec::new(),
            accent: StudyAccent::Violet,
            is_frame: true,
        },
    )
    .with_fixed_size(CanvasSize::new(500.0, 188.0))
    .with_z_index(-1);
    frame.is_container = true;
    let frame_id = graph.add_node(frame);

    let mut s1 = Node::new(
        "card",
        frame_pos + CanvasPoint::new(24.0, 42.0),
        StudyCard {
            title: "Core Synthesis".to_owned(),
            citation: String::new(),
            excerpt: "Zero-lag prepaint + O(N) FlexTree runs smoothly on Native and WebAssembly."
                .to_owned(),
            tags: vec!["WASM".to_owned()],
            accent: StudyAccent::Indigo,
            is_frame: false,
        },
    )
    .with_sizing(NodeSizing::fixed_width(215.0));
    s1.container = Some(frame_id);
    let s1_id = graph.add_node(s1);

    let mut s2 = Node::new(
        "card",
        frame_pos + CanvasPoint::new(262.0, 42.0),
        StudyCard {
            title: "Cross-Link Graph".to_owned(),
            citation: String::new(),
            excerpt: "Dashed violet reference links connect ideas across branches without cycles."
                .to_owned(),
            tags: vec!["Graph".to_owned()],
            accent: StudyAccent::Amber,
            is_frame: false,
        },
    )
    .with_sizing(NodeSizing::fixed_width(215.0));
    s2.container = Some(frame_id);
    let s2_id = graph.add_node(s2);

    // Reference cross-links.
    for (src, dst, label) in [
        (l2, s1_id, "synthesizes"),
        (r2, s1_id, "powers"),
        (r3, s2_id, "proxies on fold"),
    ] {
        let mut e = Edge::between_nodes(src, dst);
        e.data = label.to_owned();
        e.kind = EdgeKind::Reference;
        e.route = EdgeRoute::reference_link();
        graph.add_edge(e);
    }

    GraphStore::new(graph)
        .with_policy(GraphPolicy::default().with_self_loops(true))
        .with_edge_defaults(EdgeRoute::reference_link(), jellyflow::EdgeMarkerKind::None)
}

fn apply_mindmap_layout(
    store: &mut StudyStore,
    view: Option<&CanvasView>,
    mode: StudyLayoutMode,
) -> bool {
    let policy = mode.policy();
    let geometry = view
        .map(LayoutGeometry::sizes_from_view)
        .unwrap_or_default()
        .with_default_node_size(policy.default_card_size);
    if mode != StudyLayoutMode::Shoal {
        let command = MindmapCommand::TidyAllForest {
            clear_manual_offsets: true,
            rebalance_wings: false,
        };
        return matches!(
            apply_mindmap_command(
                store,
                &policy,
                &geometry,
                &mut LayoutScratch::default(),
                &command,
                |_| unreachable!(),
            ),
            Ok(ApplyOutcome::Applied(_))
        );
    }

    let parents: BTreeSet<_> = store
        .graph()
        .nodes
        .values()
        .filter_map(|n| n.branch_parent)
        .collect();
    let roots = parents
        .into_iter()
        .filter(|id| store.graph().nodes[id].branch_parent.is_none())
        .collect();
    let mut options = ShoalOptions::default().with_include_branch_hierarchy(true);
    options.spacing = LayoutSpacing {
        nodesep: 32.0,
        ranksep: 72.0,
        edgesep: 22.0,
    };
    let request = LayoutRequest::new(LayoutAlgorithm::Shoal(options))
        .with_geometry(geometry)
        .with_edge_routes(false)
        .with_scope(LayoutScope::Branches(roots));
    let Ok(result) = layout(store, &request) else {
        return false;
    };
    let changes = result.into_changes(store, &LayoutApplyOptions::geometry());
    matches!(
        store.apply_change_batch(&ChangeBatch::new(changes)),
        ApplyOutcome::Applied(_)
    )
}
