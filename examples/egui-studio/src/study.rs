use std::collections::BTreeSet;

use egui::{
    Align2, Color32, Context, FontId, Key, Order, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    TextEdit, Ui, pos2, vec2,
};
use jellyflow::{
    BranchSide, CanvasEvent, CanvasPoint, CanvasSize, CanvasView, ChangeBatch, ConnectionEndpoint,
    ContextMenuRequest, DropIntent, Edge, EdgeAnchor, EdgeKind, EdgeRoute, EmphasisMode, Graph,
    GraphChange, GraphStore, GraphTransaction, Node, NodeEmphasis, NodeId, NodeLod, NodeSizing,
    StoreError, ViewportBookmark, ViewportTransition,
};
use jellyflow_egui::{
    CanvasAppearance, CanvasTheme, EdgeStyle, EdgeStyleTarget, ExternalDragPayload, ExternalDrop,
    FlowCanvasCallbacks, FlowCanvasState, GridStyle, MiniMapNodeStyle, MiniMapNodeTarget,
    MiniMapPlacement, NodeRenderContext, ScreenOverlay, SelectionOverlayContext,
    set_nodes_locked_in_target, set_nodes_muted_in_target,
};
use jellyflow_layout::{
    GroupPadding, LayoutAlgorithm, LayoutOptions, LayoutSpacing, MindMapMode, layout,
    layout_mindmap_tree,
};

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

#[derive(Debug, Clone)]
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

pub struct StudyScene {
    pub store: GraphStore<StudyCard, String, ()>,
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

        let canvas = FlowCanvasState::default()
            .with_mindmap_preset()
            .with_appearance(appearance);

        Self {
            store,
            canvas,
            dark,
            layout_mode: StudyLayoutMode::Bilateral,
            search_query: String::new(),
            active_tag: None,
            bookmarks: Vec::new(),
            status: "Study Mindmap — Drag + Card onto any card or frame · Drag quote text to select · Click #tags or Fold · F2 to rename.".to_owned(),
            rename_draft: String::new(),
            rename_needs_focus: false,
            context_menu: None,
            settle_pass: 0,
            spawn_counter: 0,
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
        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        if apply_mindmap_layout(&mut self.store, Some(&self.canvas.engine.view), mode) {
            self.canvas.engine.sync(&self.store);
            self.canvas
                .animate_layout_from_rect_snapshot(&before, &self.store);
            let _ = self
                .canvas
                .fit_view(&self.store, 48.0, Some(ViewportTransition::millis(220)));
            self.status = format!("Applied {mode:?} layout with smooth LayoutAnimator transition.");
        }
    }

    fn start_rename(&mut self, node: NodeId) {
        if let Some(n) = self.store.graph().nodes.get(&node) {
            self.rename_draft = n.data.title.clone();
            self.rename_needs_focus = true;
            self.canvas.begin_edit(node);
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
            self.canvas.end_edit();
            self.rename_needs_focus = false;
        }
    }

    fn next_card_data(&mut self, subtitle: &str, excerpt: &str, tag: &str) -> StudyCard {
        self.spawn_counter += 1;
        const ACCENTS: [StudyAccent; 6] = [
            StudyAccent::Cyan,
            StudyAccent::Emerald,
            StudyAccent::Amber,
            StudyAccent::Violet,
            StudyAccent::Rose,
            StudyAccent::Indigo,
        ];
        let accent = ACCENTS[(self.spawn_counter as usize) % ACCENTS.len()];
        StudyCard {
            title: format!("Study Note #{}", self.spawn_counter),
            citation: subtitle.to_owned(),
            excerpt: excerpt.to_owned(),
            tags: vec![tag.to_owned()],
            accent,
            is_frame: false,
        }
    }

    fn spawn_quick_card(&mut self) {
        let parent = self
            .canvas
            .engine
            .view
            .selection
            .nodes
            .iter()
            .copied()
            .find(|id| {
                self.store
                    .graph()
                    .nodes
                    .get(id)
                    .is_some_and(|n| !n.data.is_frame && n.container.is_none())
            })
            .or_else(|| {
                self.store
                    .graph()
                    .nodes
                    .values()
                    .find(|n| {
                        !n.data.is_frame && n.branch_parent.is_none() && n.container.is_none()
                    })
                    .map(|n| n.id)
            });
        if let Some(parent_id) = parent {
            let side = self
                .store
                .graph()
                .nodes
                .get(&parent_id)
                .map_or(BranchSide::Right, |n| n.branch_side);
            let pos = self
                .store
                .graph()
                .nodes
                .get(&parent_id)
                .map_or(CanvasPoint::default(), |n| n.pos);
            self.commit_external_drop(
                DropIntent::AsChild {
                    parent: parent_id,
                    side,
                },
                pos,
            );
        }
    }

    pub(crate) fn handle_external_drop(&mut self, drop: ExternalDrop) {
        self.commit_external_drop(drop.intent, drop.canvas_pos);
    }

    pub(crate) fn commit_external_drop(&mut self, intent: DropIntent, canvas_pos: CanvasPoint) {
        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        let mode = self.layout_mode;

        match intent {
            DropIntent::MergeInto { target } => {
                self.spawn_counter += 1;
                let note_num = self.spawn_counter;
                let merged = self
                    .store
                    .update_node_data(target, |card| {
                        if !card.excerpt.is_empty() {
                            card.excerpt.push('\n');
                        }
                        card.excerpt
                            .push_str(&format!("• Merged drop note #{note_num} into this card."));
                    })
                    .is_ok();
                if merged {
                    self.canvas.select_node(&self.store, Some(target));
                    self.status =
                        "Merged dropped note into target card (1 atomic Undo).".to_owned();
                }
            }
            DropIntent::AsChild { parent, side } => {
                let next_order = self
                    .store
                    .graph()
                    .nodes
                    .values()
                    .filter(|n| n.branch_parent == Some(parent) && n.branch_side == side)
                    .map(|n| n.sibling_order)
                    .max()
                    .map_or(0, |m| m.saturating_add(1));
                let card = self.next_card_data(
                    "Attached",
                    "Dropped onto outer flank as a branch child — press Undo to revert atomically.",
                    "Branch",
                );
                let mut node =
                    Node::new("card", canvas_pos, card).with_sizing(NodeSizing::fixed_width(225.0));
                node.branch_parent = Some(parent);
                node.branch_side = side;
                node.sibling_order = next_order;
                let nid = node.id;
                let view_ref = &self.canvas.engine.view;
                let ok = self
                    .store
                    .transaction(|tx| {
                        let _ = tx.add_node_with_ports(node, [])?;
                        let (eid, _) = tx.connect_with_data(
                            ConnectionEndpoint::floating(parent),
                            ConnectionEndpoint::floating(nid),
                            EdgeKind::Structural,
                            String::new(),
                        )?;
                        let _ = tx.set_edge_route(eid, EdgeRoute::mindmap_branch(), None)?;
                        let changes =
                            compute_mindmap_layout_changes(tx.graph(), Some(view_ref), mode);
                        apply_layout_changes_in_tx(tx, changes)?;
                        Ok(())
                    })
                    .is_ok();
                if ok {
                    self.canvas.engine.sync(&self.store);
                    self.canvas
                        .animate_layout_from_rect_snapshot(&before, &self.store);
                    self.canvas.select_node(&self.store, Some(nid));
                    self.status =
                        "Dropped & attached new child card with smooth reflow (1 atomic Undo)."
                            .to_owned();
                }
            }
            DropIntent::InsertSibling {
                parent,
                before_node,
                after_node,
                sibling_order,
                ..
            } => {
                let side = before_node
                    .or(after_node)
                    .and_then(|id| self.store.graph().nodes.get(&id))
                    .map_or(BranchSide::Right, |n| n.branch_side);
                let card = self.next_card_data(
                    "Sibling",
                    "Inserted between sibling cards via edge-band drop zone (1 atomic Undo).",
                    "Sibling",
                );
                let mut node =
                    Node::new("card", canvas_pos, card).with_sizing(NodeSizing::fixed_width(225.0));
                node.branch_parent = parent;
                node.branch_side = side;
                node.sibling_order = sibling_order;
                let nid = node.id;
                let view_ref = &self.canvas.engine.view;
                let ok = self
                    .store
                    .transaction(|tx| {
                        let _ = tx.add_node_with_ports(node, [])?;
                        if let Some(p) = parent {
                            let (eid, _) = tx.connect_with_data(
                                ConnectionEndpoint::floating(p),
                                ConnectionEndpoint::floating(nid),
                                EdgeKind::Structural,
                                String::new(),
                            )?;
                            let _ = tx.set_edge_route(eid, EdgeRoute::mindmap_branch(), None)?;
                        }
                        let changes =
                            compute_mindmap_layout_changes(tx.graph(), Some(view_ref), mode);
                        apply_layout_changes_in_tx(tx, changes)?;
                        Ok(())
                    })
                    .is_ok();
                if ok {
                    self.canvas.engine.sync(&self.store);
                    self.canvas
                        .animate_layout_from_rect_snapshot(&before, &self.store);
                    self.canvas.select_node(&self.store, Some(nid));
                    self.status =
                        "Inserted sibling card into branch order with smooth reflow (1 atomic Undo)."
                            .to_owned();
                }
            }
            DropIntent::InsideContainer { container } => {
                let card = self.next_card_data(
                    "Framed",
                    "Dropped inside spatial container frame — frame resized cleanly in 1 Undo.",
                    "Frame",
                );
                let pos = CanvasPoint::new(canvas_pos.x - 108.0, canvas_pos.y - 48.0);
                let mut node =
                    Node::new("card", pos, card).with_sizing(NodeSizing::fixed_width(215.0));
                node.container = Some(container);
                let nid = node.id;
                let view_ref = &self.canvas.engine.view;
                let ok = self
                    .store
                    .transaction(|tx| {
                        let _ = tx.add_node_with_ports(node, [])?;
                        let changes =
                            compute_mindmap_layout_changes(tx.graph(), Some(view_ref), mode);
                        apply_layout_changes_in_tx(tx, changes)?;
                        Ok(())
                    })
                    .is_ok();
                if ok {
                    self.canvas.engine.sync(&self.store);
                    self.canvas
                        .animate_layout_from_rect_snapshot(&before, &self.store);
                    self.canvas.select_node(&self.store, Some(nid));
                    self.status =
                        "Dropped card inside Synthesis Frame and resized frame (1 atomic Undo)."
                            .to_owned();
                }
            }
            DropIntent::SpliceEdge { edge, canvas_pos } => {
                let card = self.next_card_data(
                    "Spliced",
                    "Spliced directly onto an existing connection in 1 atomic Undo step.",
                    "Splice",
                );
                let pos = CanvasPoint::new(canvas_pos.x - 110.0, canvas_pos.y - 48.0);
                let node = Node::new("card", pos, card).with_sizing(NodeSizing::fixed_width(220.0));
                if let Ok((nid, _, _)) = self.store.insert_node_onto_edge(
                    edge,
                    node,
                    [],
                    EdgeAnchor::default(),
                    EdgeAnchor::default(),
                ) {
                    self.canvas.select_node(&self.store, Some(nid));
                    self.status = "Spliced study card onto link (1 atomic Undo).".to_owned();
                }
            }
            DropIntent::Canvas { pos } => {
                let card = self.next_card_data(
                    "Draft",
                    "Dropped onto open canvas — drag onto another card to attach or merge.",
                    "Note",
                );
                let node = Node::new("card", CanvasPoint::new(pos.x - 110.0, pos.y - 48.0), card)
                    .with_sizing(NodeSizing::fixed_width(220.0));
                let nid = node.id;
                if self.store.add_node(node).is_ok() {
                    self.canvas.select_node(&self.store, Some(nid));
                    self.status = "Dropped new study card onto canvas (1 atomic Undo).".to_owned();
                }
            }
            _ => {
                let card = self.next_card_data(
                    "Draft",
                    "Dropped onto open canvas — drag onto another card to attach or merge.",
                    "Note",
                );
                let node = Node::new(
                    "card",
                    CanvasPoint::new(canvas_pos.x - 110.0, canvas_pos.y - 48.0),
                    card,
                )
                .with_sizing(NodeSizing::fixed_width(220.0));
                let nid = node.id;
                if self.store.add_node(node).is_ok() {
                    self.canvas.select_node(&self.store, Some(nid));
                    self.status = "Dropped new study card onto canvas (1 atomic Undo).".to_owned();
                }
            }
        }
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
                    "Click to add a child card, or drag onto any card/frame for live drop-zone previews",
                );
            if card_resp.drag_started() {
                self.canvas.begin_external_drag(ExternalDragPayload::new(
                    "study-card",
                    "New Study Card",
                ));
            } else if card_resp.clicked() {
                self.spawn_quick_card();
            }
            if ui.button("Undo").clicked() && self.store.undo() {
                self.canvas.engine.sync(&self.store);
                self.status = "Undo".to_owned();
            }
            if ui.button("Redo").clicked() && self.store.redo() {
                self.canvas.engine.sync(&self.store);
                self.status = "Redo".to_owned();
            }
            if ui.button("Fit").clicked() {
                let _ =
                    self.canvas
                        .fit_view(&self.store, 48.0, Some(ViewportTransition::millis(220)));
            }
            ui.add_enabled_ui(self.canvas.can_navigate_back(), |ui| {
                if ui
                    .button("←")
                    .on_hover_text("Camera Back (Alt+Left)")
                    .clicked()
                {
                    self.canvas
                        .navigate_back(Some(ViewportTransition::millis(220)));
                }
            });
            ui.add_enabled_ui(self.canvas.can_navigate_forward(), |ui| {
                if ui
                    .button("→")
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
            let zoom_pct = (self.canvas.engine.view.viewport.zoom * 100.0).round() as i32;
            ui.label(
                RichText::new(format!(
                    "{:?} · {zoom_pct}%",
                    self.canvas
                        .render_options
                        .resolve_lod(self.canvas.engine.view.viewport.zoom)
                ))
                .monospace()
                .weak(),
            );
        });
    }

    pub fn ui_canvas(&mut self, ctx: &Context, ui: &mut Ui) {
        let dark = self.dark;
        let active_tag = self.active_tag.clone();
        let mut clicked_tag: Option<String> = None;
        let mut clicked_fold: Option<NodeId> = None;
        let mut rename_commit: Option<bool> = None;
        let mut overlay_action: Option<StudyOverlayAction> = None;
        let mut rename_draft = self.rename_draft.clone();
        let mut rename_needs_focus = self.rename_needs_focus;

        let mut draw_node = |ui: &mut Ui,
                             store: &GraphStore<StudyCard, String, ()>,
                             nc: &mut NodeRenderContext<'_>| {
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
                                if rename_needs_focus {
                                    edit.request_focus();
                                    rename_needs_focus = false;
                                }
                                if edit.lost_focus() {
                                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                                    let esc = ui.input(|i| i.key_pressed(Key::Escape));
                                    if enter {
                                        rename_commit = Some(true);
                                    } else if esc {
                                        rename_commit = Some(false);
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

        let mut edge_style =
            |_: &GraphStore<StudyCard, String, ()>, target: EdgeStyleTarget| match target {
                EdgeStyleTarget::Edge {
                    kind: EdgeKind::Reference,
                    ..
                } => EdgeStyle::default()
                    .with_color(StudyAccent::Violet.color(dark))
                    .with_dash(6.0, 5.0)
                    .with_width(1.9),
                _ => EdgeStyle::default().with_width(2.0),
            };

        let mut minimap_style = |store: &GraphStore<StudyCard, String, ()>,
                                 target: MiniMapNodeTarget| {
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

        let mut sel_overlay = |ui: &mut Ui,
                               store: &GraphStore<StudyCard, String, ()>,
                               sc: SelectionOverlayContext| {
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

        let resp = self.canvas.show(ui, &mut self.store, &mut callbacks);
        self.rename_draft = rename_draft;
        self.rename_needs_focus = rename_needs_focus;

        if self.settle_pass < 2 && resp.response.rect.width() > 64.0 {
            if self.settle_pass == 1 {
                // Re-run layout once frame-0 canonical card heights have been measured into the view.
                if apply_mindmap_layout(
                    &mut self.store,
                    Some(&self.canvas.engine.view),
                    self.layout_mode,
                ) {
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
        }
        if let Some(tag) = clicked_tag {
            self.active_tag = if self.active_tag.as_deref() == Some(tag.as_str()) {
                None
            } else {
                Some(tag)
            };
            self.refresh_emphasis();
        }
        if let Some(nid) = clicked_fold
            && self.canvas.toggle_view_collapsed(&self.store, nid)
        {
            self.status = "Toggled branch fold with smooth unfold spawn animation.".to_owned();
        }
        if let Some(action) = overlay_action {
            match action {
                StudyOverlayAction::Mute(nodes, muted) => {
                    let _ = set_nodes_muted_in_target(&mut self.store, nodes, muted);
                    self.canvas.engine.sync(&self.store);
                }
                StudyOverlayAction::Lock(nodes, locked) => {
                    let _ = set_nodes_locked_in_target(&mut self.store, nodes, locked);
                    self.canvas.engine.sync(&self.store);
                }
                StudyOverlayAction::Rename(node) => self.start_rename(node),
                StudyOverlayAction::Fold(node) => {
                    let _ = self.canvas.toggle_view_collapsed(&self.store, node);
                }
            }
        }
        for ev in resp.events {
            if let CanvasEvent::EditRequested(node) = ev {
                self.start_rename(node);
            }
        }
        if let Some(ext_drop) = resp.external_drop {
            self.handle_external_drop(ext_drop);
        }
        if let Some(menu) = resp.context_menu {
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
                            jellyflow::CanvasHitTarget::ForegroundNode(nid)
                            | jellyflow::CanvasHitTarget::BackdropNode(nid) => {
                                if ui.button("Rename (F2)").clicked() {
                                    self.start_rename(nid);
                                    close = true;
                                }
                                if ui.button("Toggle Fold (F)").clicked() {
                                    let _ = self.canvas.toggle_view_collapsed(&self.store, nid);
                                    close = true;
                                }
                                if ui.button("Focus Subtree").clicked() {
                                    let _ = self.canvas.set_focus_root(&self.store, Some(nid));
                                    let _ = self.canvas.fit_view(
                                        &self.store,
                                        48.0,
                                        Some(ViewportTransition::millis(220)),
                                    );
                                    close = true;
                                }
                                if ui.button("Exit Focus").clicked() {
                                    let _ = self.canvas.set_focus_root(&self.store, None);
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
    }
}

enum StudyOverlayAction {
    Mute(Vec<NodeId>, bool),
    Lock(Vec<NodeId>, bool),
    Rename(NodeId),
    Fold(NodeId),
}

fn build_seed_study_store() -> GraphStore<StudyCard, String, ()> {
    let mut graph: Graph<StudyCard, String, ()> = Graph::new();

    let add_card = |g: &mut Graph<StudyCard, String, ()>,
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
        let id = g.add_node(n);
        if let Some(p) = parent {
            let mut e = Edge::between_nodes(p, id);
            e.kind = EdgeKind::Structural;
            e.route = EdgeRoute::mindmap_branch();
            g.add_edge(e);
        }
        id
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
        0,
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
        1,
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

    // Spatial container frame below the mindmap holding synthesis cards.
    let mut frame = Node::new(
        "frame",
        CanvasPoint::new(-220.0, 320.0),
        StudyCard {
            title: "Synthesis Frame".to_owned(),
            citation: String::new(),
            excerpt: String::new(),
            tags: Vec::new(),
            accent: StudyAccent::Violet,
            is_frame: true,
        },
    )
    .with_fixed_size(CanvasSize::new(500.0, 150.0))
    .with_z_index(-1);
    frame.is_container = true;
    let frame_id = graph.add_node(frame);

    let mut s1 = Node::new(
        "card",
        CanvasPoint::new(-196.0, 362.0),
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
        CanvasPoint::new(42.0, 362.0),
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
}

fn mindmap_branch_scope(graph: &Graph<StudyCard, String, ()>) -> Vec<NodeId> {
    graph
        .nodes
        .values()
        .filter(|n| !n.data.is_frame && n.container.is_none())
        .map(|n| n.id)
        .collect()
}

pub(crate) fn compute_mindmap_layout_changes(
    graph: &Graph<StudyCard, String, ()>,
    view: Option<&CanvasView>,
    mode: StudyLayoutMode,
) -> Vec<GraphChange> {
    let scope = mindmap_branch_scope(graph);
    let base = match view {
        Some(v) => LayoutOptions::from_view(graph, v),
        None => LayoutOptions::default(),
    }
    .with_default_node_size(CanvasSize::new(240.0, 136.0))
    .with_scope(scope);

    let opts = match mode {
        StudyLayoutMode::Bilateral => {
            base.with_mindmap_mode(MindMapMode::Bilateral)
                .with_spacing(LayoutSpacing {
                    nodesep: 28.0,
                    ranksep: 68.0,
                    edgesep: 20.0,
                })
        }
        StudyLayoutMode::Right => {
            base.with_mindmap_mode(MindMapMode::Right)
                .with_spacing(LayoutSpacing {
                    nodesep: 28.0,
                    ranksep: 68.0,
                    edgesep: 20.0,
                })
        }
        StudyLayoutMode::Outline => base
            .with_mindmap_mode(MindMapMode::IndentOutline)
            .with_spacing(LayoutSpacing {
                nodesep: 22.0,
                ranksep: 52.0,
                edgesep: 16.0,
            }),
        StudyLayoutMode::Shoal => base.with_spacing(LayoutSpacing {
            nodesep: 32.0,
            ranksep: 72.0,
            edgesep: 22.0,
        }),
    };
    let result = match mode {
        StudyLayoutMode::Shoal => layout(graph, LayoutAlgorithm::Dag, &opts),
        _ => layout_mindmap_tree(graph, &opts),
    };
    let Ok(res) = result else {
        return Vec::new();
    };

    let mut moves: Vec<(NodeId, CanvasPoint)> = res
        .nodes
        .iter()
        .map(|placed| (placed.node, placed.pos))
        .collect();
    let mut extra_changes: Vec<GraphChange> = Vec::new();

    // Keep the Synthesis Frame and its member cards arranged side-by-side cleanly beneath the tree
    // using live measured card sizes so the frame never clips its members on any layout mode.
    let frame_id = graph.nodes.values().find(|n| n.data.is_frame).map(|n| n.id);
    if let Some(fid) = frame_id {
        let mut tree_min_x = f32::INFINITY;
        let mut tree_max_x = f32::NEG_INFINITY;
        let mut tree_max_y = f32::NEG_INFINITY;
        for placed in &res.nodes {
            tree_min_x = tree_min_x.min(placed.pos.x);
            tree_max_x = tree_max_x.max(placed.pos.x + placed.size.width);
            tree_max_y = tree_max_y.max(placed.pos.y + placed.size.height);
        }

        let mut members: Vec<NodeId> = graph
            .nodes
            .values()
            .filter(|n| n.container == Some(fid))
            .map(|n| n.id)
            .collect();
        members.sort();

        if tree_min_x.is_finite() && !members.is_empty() {
            let member_gap = 24.0_f32;
            let member_sizes: Vec<CanvasSize> = members
                .iter()
                .map(|&mid| {
                    view.and_then(|v| v.node_size(mid))
                        .unwrap_or(CanvasSize::new(215.0, 124.0))
                })
                .collect();
            let total_w: f32 = member_sizes.iter().map(|s| s.width).sum::<f32>()
                + member_gap * (members.len().saturating_sub(1) as f32);
            let max_h: f32 = member_sizes
                .iter()
                .map(|s| s.height)
                .fold(100.0_f32, f32::max);

            let pad = GroupPadding::default();
            let start_x = if mode == StudyLayoutMode::Outline {
                tree_min_x + pad.left
            } else {
                (tree_min_x + tree_max_x) * 0.5 - total_w * 0.5
            };
            let member_y = tree_max_y + 76.0;

            let mut cursor_x = start_x;
            for (&mid, size) in members.iter().zip(&member_sizes) {
                moves.push((mid, CanvasPoint::new(cursor_x, member_y)));
                cursor_x += size.width + member_gap;
            }
            moves.push((
                fid,
                CanvasPoint::new(start_x - pad.left, member_y - pad.top),
            ));
            extra_changes.push(GraphChange::ResizeNode {
                node: fid,
                sizing: NodeSizing::fixed(
                    total_w + pad.left + pad.right,
                    max_h + pad.top + pad.bottom,
                ),
            });
        }
    }

    let mut changes = Vec::with_capacity(1 + extra_changes.len());
    if !moves.is_empty() {
        changes.push(GraphChange::MoveNodes(moves));
    }
    changes.extend(extra_changes);
    changes
}

fn apply_layout_changes_in_tx(
    tx: &mut GraphTransaction<'_, StudyCard, String, ()>,
    changes: Vec<GraphChange>,
) -> Result<(), StoreError> {
    for change in changes {
        match change {
            GraphChange::MoveNodes(pairs) => {
                let _ = tx.move_nodes(pairs)?;
            }
            GraphChange::ResizeNode { node, sizing } => {
                let _ = tx.resize_node(node, sizing)?;
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn apply_mindmap_layout(
    store: &mut GraphStore<StudyCard, String, ()>,
    view: Option<&CanvasView>,
    mode: StudyLayoutMode,
) -> bool {
    let changes = compute_mindmap_layout_changes(store.graph(), view, mode);
    if changes.is_empty() {
        return false;
    }
    store
        .apply_change_batch(&ChangeBatch::new(changes, None))
        .applied
}
