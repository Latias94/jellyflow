mod drop;
mod editing;
pub(crate) mod styles;

#[cfg(test)]
mod parity;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod showcase;

use std::cell::RefCell;
use std::collections::BTreeSet;

use egui::{
    Align2, Color32, Context, FontId, Key, Order, Rect, RichText, Sense, Stroke, StrokeKind,
    TextEdit, Ui, pos2, vec2,
};
use jellyflow::{
    ApplyOutcome, BranchLayoutMode, BranchSide, CanvasEvent, CanvasPoint, CanvasProfile,
    CanvasSize, CanvasView, DropCommitOutcome, DropIntent, DropMergeMode, DropPreview, DropRequest,
    Edge, EdgeKind, EdgeRoute, EditPhase, EditReconcile, EditSession, EmphasisMode, Graph,
    GraphChange, GraphPolicy, GraphSource, GraphStore, HitTarget, Node, NodeEmphasis, NodeId,
    NodeLod, NodeSizing, RevealOptions, TextDragPolicy, ViewSize, ViewportTransition,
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
    BranchPaletteCache, CollectorTarget, MindmapCommand, MindmapLayoutStrategy, MindmapPolicy,
    MindmapTheme, NodeShape, ReflowAnchorPolicy, RevealReturnStack, plan_ghost_slot,
    plan_mindmap_command, reveal_node_compacted,
};

use self::drop::{EXCERPT, commit_drop};
use self::styles::{Preset, color};

const COMPACT_ZOOM: f32 = 0.45;
const OVERVIEW_ZOOM: f32 = 0.24;

pub(crate) type StudyGraph = Graph<StudyCard, String, ()>;
pub(crate) type StudyStore = GraphStore<StudyCard, String, ()>;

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StudyLayoutMode {
    TopDown,
    Radial(jellyflow_layout::RadialOptions),
    Bilateral,
    Right,
    Outline,
    Shoal,
}

impl StudyCard {
    pub(crate) fn topic(title: &str) -> Node<Self> {
        Node::new(
            "topic",
            CanvasPoint::default(),
            Self {
                title: title.into(),
                citation: String::new(),
                excerpt: String::new(),
                tags: Vec::new(),
                accent: StudyAccent::Indigo,
                is_frame: false,
            },
        )
    }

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
    pub(crate) fn tree_modes() -> [(&'static str, Self); 5] {
        [
            ("Bilateral", Self::Bilateral),
            ("Right", Self::Right),
            ("TopDown", Self::TopDown),
            ("Radial", Self::Radial(Default::default())),
            ("Outline", Self::Outline),
        ]
    }

    fn policy(self) -> MindmapPolicy {
        let mut policy = MindmapPolicy::default();
        policy.default_layout = match self {
            Self::Bilateral => BranchLayoutMode::Bilateral,
            Self::TopDown => BranchLayoutMode::TopDown,
            Self::Radial(options) => {
                policy.layout_strategy = MindmapLayoutStrategy::Radial(options);
                BranchLayoutMode::Bilateral
            }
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

struct Rename {
    edit: EditSession<String>,
    needs_focus: bool,
}

struct StudyMenu {
    popup: crate::CanvasMenu,
    card: Option<(NodeId, String)>,
}

struct FilterKey {
    query: String,
    tag: Option<String>,
    document: jellyflow::DocumentKey,
    topology: u64,
    content: u64,
}

pub struct StudyScene {
    pub store: StudyStore,
    pub canvas: FlowCanvasState,
    pub dark: bool,
    pub(crate) preset: Preset,
    pub(crate) theme: MindmapTheme,
    pub(crate) palette: RefCell<BranchPaletteCache>,
    topics: bool,
    pub(crate) changed_topic_folds: BTreeSet<NodeId>,
    viewport_size: ViewSize,
    reveal_return: RevealReturnStack,
    rename: Option<Rename>,
    filter_key: Option<FilterKey>,
    theme_layout_pending: bool,
    pub layout_mode: StudyLayoutMode,
    pub search_query: String,
    pub active_tag: Option<String>,
    pub status: String,

    context_menu: Option<StudyMenu>,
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

        Self::with_store(store, dark, false)
    }

    pub(crate) fn for_topics(store: StudyStore) -> Self {
        let mut editor = Self::with_store(store, false, true);
        editor.canvas.appearance.minimap = MiniMapPlacement::Hidden;
        editor.set_preset(Preset::Organic);
        editor
    }

    fn with_store(store: StudyStore, dark: bool, topics: bool) -> Self {
        let preset = Preset::Study;
        let mut theme = preset.theme();
        if dark {
            theme.palette = jellyflow_mindmap::ColorPalette::midnight_dark();
        }
        let mut appearance = CanvasAppearance::default()
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_size(vec2(160.0, 102.0));
        styles::apply_palette(&mut appearance, &theme.palette);

        let mut profile = CanvasProfile::mindmap();
        profile.text = TextDragPolicy::SelectWhenSelected;
        profile.scene.structural_connectors = theme.structural_connector_mode();
        profile.drop.orientation = theme.skeleton.default_layout;
        profile.drop.merge_mode = DropMergeMode::AltOnly;
        profile.scene.compact_zoom = Some(COMPACT_ZOOM);
        profile.scene.overview_zoom = Some(OVERVIEW_ZOOM);
        profile.scene.include_unmeasured_offscreen = true;
        let canvas = FlowCanvasState::new(profile)
            .with_context_menu(true)
            .with_appearance(appearance);

        Self {
            store,
            topics,
            changed_topic_folds: BTreeSet::new(),
            canvas,
            dark,
            preset,
            theme,
            theme_layout_pending: false,
            palette: Default::default(),
            viewport_size: ViewSize::default(),
            reveal_return: RevealReturnStack::default(),
            rename: None,
            filter_key: None,
            layout_mode: StudyLayoutMode::Bilateral,
            search_query: String::new(),
            active_tag: None,
            status: "Enter adds a sibling, Tab adds a child, Shift+Tab outdents. F2 renames a card. Alt-drop to merge.".to_owned(),

            context_menu: None,
            settle_pass: if topics { 2 } else { 0 },
            spawn_counter: 0,
            collector: None,
            ime_active: false,
            layout_scratch: LayoutScratch::default(),
        }
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.suspend_rename();
        self.preset = match (self.preset, dark) {
            (Preset::Organic, true) => Preset::Midnight,
            (Preset::Midnight, false) => Preset::Organic,
            _ => self.preset,
        };
        let palette = self.preset.theme().palette;
        self.theme.palette = if palette.surface.dark == dark {
            palette
        } else if dark {
            jellyflow_mindmap::ColorPalette::midnight_dark()
        } else {
            jellyflow_mindmap::ColorPalette::nordic_light()
        };
        self.dark = dark;
        styles::apply_palette(&mut self.canvas.appearance, &self.theme.palette);
    }

    pub(crate) fn set_preset(&mut self, preset: Preset) {
        self.suspend_rename();
        let theme = preset.theme();
        let palette_only = self.theme.skeleton == theme.skeleton;
        self.preset = preset;
        self.theme = theme;
        self.dark = self.theme.palette.surface.dark;
        styles::apply_palette(&mut self.canvas.appearance, &self.theme.palette);
        if palette_only {
            return;
        }
        self.layout_mode = match self.theme.layout_strategy() {
            MindmapLayoutStrategy::Radial(options) => StudyLayoutMode::Radial(options),
            _ if self.theme.skeleton.default_layout == BranchLayoutMode::TopDown => {
                StudyLayoutMode::TopDown
            }
            _ => StudyLayoutMode::Bilateral,
        };
        let mut profile = *self.canvas.engine.profile();
        profile.scene.structural_connectors = self.theme.structural_connector_mode();
        profile.drop.orientation = self.theme.skeleton.default_layout;
        // Take a full measurement pass even when the previous theme fitted at compact zoom.
        profile.scene.compact_zoom = None;
        profile.scene.overview_zoom = None;
        self.reveal_return.clear();
        self.canvas.reset_profile_preserving_view(profile);
        if self.topics {
            return;
        }
        // Measure at native scale so minimum screen font sizes do not inflate tiny cards.
        self.canvas
            .engine
            .set_viewport(jellyflow::ViewportTransform::default());
        self.theme_layout_pending = true;
    }

    pub(crate) fn sync_topic_profile(&mut self) {
        let mut profile = *self.canvas.engine.profile();
        profile.drop.orientation = self.layout_mode.policy().default_layout;
        profile.scene.compact_zoom = Some(COMPACT_ZOOM);
        profile.scene.overview_zoom = Some(0.18);
        self.canvas.engine.set_profile(profile);
    }

    pub(crate) fn policy(&self) -> MindmapPolicy {
        let mut policy = self.layout_mode.policy();
        if self.topics {
            match &mut policy.layout_strategy {
                MindmapLayoutStrategy::Radial(options) => {
                    // Place the long summary branch on the wide axis of the viewport.
                    options.direction = jellyflow_layout::LayoutDirection::BottomToTop;
                    options.node_gap = 6.0;
                    options.rank_gap = 10.0;
                }
                _ if self.layout_mode == StudyLayoutMode::TopDown => {
                    policy.spacing.nodesep = 12.0;
                }
                _ if self.layout_mode == StudyLayoutMode::Bilateral => {
                    policy.spacing.nodesep = 42.0;
                    policy.spacing.ranksep = 48.0;
                }
                _ => {}
            }
        }
        policy
    }

    fn refresh_emphasis(&mut self) {
        let document = self.store.document_key();
        let rev = self.store.revisions();
        if self.filter_key.as_ref().is_some_and(|k| {
            k.query == self.search_query
                && k.tag == self.active_tag
                && k.document == document
                && k.topology == rev.topology
                && k.content == rev.content
        }) {
            return;
        }
        self.filter_key = Some(FilterKey {
            query: self.search_query.clone(),
            tag: self.active_tag.clone(),
            document,
            topology: rev.topology,
            content: rev.content,
        });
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
        self.reveal_return.clear();
        let switching_theme = std::mem::take(&mut self.theme_layout_pending);
        self.layout_mode = mode;
        let mut profile = *self.canvas.engine.profile();
        profile.drop.orientation = mode.policy().default_layout;
        profile.scene.compact_zoom = Some(COMPACT_ZOOM);
        profile.scene.overview_zoom = Some(OVERVIEW_ZOOM);
        self.canvas.engine.set_profile(profile);
        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        self.canvas.engine.clear_view_layout_overrides(None, false);
        let changed = apply_mindmap_layout(&mut self.store, Some(self.canvas.engine.view()), mode);
        self.canvas.engine.sync(&self.store);
        self.refresh_fold_layout();
        if changed {
            self.canvas
                .animate_layout_from_rect_snapshot(&before, &self.store);
        }
        self.fit_layout(
            46.0,
            (!switching_theme).then_some(ViewportTransition::millis(220)),
        );
        self.status = format!("Applied {mode:?} layout.");
    }

    fn fit_layout(&mut self, padding: f32, transition: Option<ViewportTransition>) {
        self.reveal_return.clear();
        self.canvas.engine.sync(&self.store);
        if let Some(bounds) = self.canvas.engine.view().content_bounds(&self.store, false) {
            self.canvas.engine.fit_bounds_avoiding_panel(
                bounds,
                self.viewport_size,
                self.canvas.minimap_bounds(),
                padding,
                transition,
            );
        }
    }

    pub(crate) fn fit_topics(&mut self, transition: Option<ViewportTransition>) {
        let padding = (self.viewport_size.width * 0.035).min(32.0);
        self.fit_layout(padding, transition);
    }

    fn reveal_node(&mut self, node: NodeId, editing: bool) {
        if !self.topics && !editing {
            self.canvas.engine.sync(&self.store);
            // Arrow navigation returns to the prior card. A camera-only reveal
            // with no selection leaves subsequent selections alone.
            let restore_selection = !self.canvas.engine.view().selection().nodes.is_empty();
            let policy = self.policy();
            match reveal_node_compacted(
                &self.store,
                &mut self.canvas.engine,
                &policy,
                &mut self.layout_scratch,
                node,
                RevealOptions::default().with_restore_selection(restore_selection),
                Some(ViewportTransition::FAST),
            ) {
                Ok(Some((plan, _)))
                    if plan.moved
                        || !plan.unfolded_ancestors.is_empty()
                        || plan.exit_focus_root =>
                {
                    self.reveal_return.push_merged(plan.restore);
                }
                Err(error) => self.status = error.to_string(),
                _ => {}
            }
            return;
        }
        let engine = &self.canvas.engine;
        let Some(rect) = engine.view().node_rect(&self.store, node) else {
            return;
        };
        let viewport = engine.viewport();
        let visible = engine
            .safe_viewport_rect(self.viewport_size)
            .to_canvas_rect(viewport)
            .is_some_and(|bounds| bounds.contains_rect(rect));
        let zoom_in = editing && self.lod() != NodeLod::Full;
        if (!visible || zoom_in)
            && let Some(center) = rect.center()
        {
            let zoom = if zoom_in { 1.0 } else { viewport.zoom };
            self.canvas
                .center_on(center, zoom, Some(ViewportTransition::FAST));
        }
    }

    fn cancel_rename(&mut self) {
        self.rename = None;
        self.canvas.set_editing_node(None);
    }

    pub(crate) fn suspend_rename(&mut self) {
        if let Some(session) = &mut self.rename {
            session.edit.suspend();
            session.needs_focus = false;
            self.canvas.set_editing_node(None);
        }
    }

    pub(crate) fn reconcile_rename(&mut self) -> Option<EditReconcile> {
        let edit = &mut self.rename.as_mut()?.edit;
        let live = self
            .store
            .graph()
            .nodes
            .get(&edit.target())
            .map(|n| &n.data.title);
        let state = edit.reconcile(self.store.document_key(), live);
        match state {
            EditReconcile::WrongDocument => self.cancel_rename(),
            EditReconcile::Conflicted | EditReconcile::Missing => self.suspend_rename(),
            _ => {}
        }
        Some(state)
    }

    fn start_rename(&mut self, node: NodeId) {
        self.reconcile_rename();
        let Some(card) = self.store.graph().nodes.get(&node) else {
            return;
        };
        if card.data.is_frame || card.is_container {
            return;
        }
        if let Some(session) = &mut self.rename {
            if session.edit.target() == node {
                if session.edit.conflict().is_none() {
                    session.needs_focus = true;
                    self.reveal_node(node, true);
                    self.promote_rename();
                }
                return;
            }
            if session.edit.is_dirty() {
                self.status = "Finish the current rename first.".into();
                return;
            }
        }
        self.rename = Some(Rename {
            edit: EditSession::new_pending(
                self.store.document_key(),
                node,
                card.data.title.clone(),
            ),
            needs_focus: true,
        });
        self.reveal_node(node, true);
        self.promote_rename();
    }

    fn promote_rename(&mut self) {
        if self.canvas.engine.is_viewport_moving() {
            return;
        }
        let full = self.lod() == NodeLod::Full;
        let Some(session) = &mut self.rename else {
            return;
        };
        let edit = &mut session.edit;
        if edit.phase() == EditPhase::Active || !session.needs_focus {
            return;
        }
        let node = edit.target();
        if full && self.canvas.engine.view().is_node_effectively_visible(node) {
            edit.promote_active();
            self.canvas.set_editing_node(Some(node));
        } else {
            self.suspend_rename();
        }
    }

    fn commit_rename(&mut self, commit: bool, painter: &egui::Painter) {
        if !commit {
            self.cancel_rename();
            return;
        }
        if !matches!(
            self.reconcile_rename(),
            Some(EditReconcile::Dirty | EditReconcile::Clean)
        ) {
            return;
        }
        let edit = &self.rename.as_ref().unwrap().edit;
        let node = edit.target();
        let card = &self.store.graph().nodes[&node];
        let next = edit.draft().trim();
        if !edit.is_dirty() || next == card.data.title {
            self.rename = None;
            self.canvas.set_editing_node(None);
            return;
        }
        if next.is_empty() {
            self.suspend_rename();
            self.status = "Enter a non-empty title.".into();
            return;
        }
        let style = styles::node_style(&self.palette, &self.theme, &self.store, node);
        let mut geometry = LayoutGeometry::sizes_from_view(self.canvas.engine.view());
        let old = styles::measure_card(painter, card, style, &geometry);
        let mut renamed = card.clone();
        renamed.data.title = next.to_owned();
        let new = if self.topics {
            styles::topic_size(
                painter,
                next,
                style,
                self.canvas.engine.view().has_branch_children(node),
            )
        } else {
            styles::measure_card(painter, &renamed, style, &geometry)
        };
        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        geometry.node_sizes.insert(node, new);
        let policy = self
            .policy()
            .with_reflow_anchor(ReflowAnchorPolicy::LocalSlackFirst);
        let outcome = self
            .store
            .try_transaction::<_, jellyflow_mindmap::MindmapError>(|tx| {
                tx.update_node_data(node, |card| card.title = renamed.data.title)?;
                if self.topics {
                    tx.resize_node(node, NodeSizing::fixed_size(new))?;
                }
                if old != new {
                    let changes = if self.layout_mode == StudyLayoutMode::Shoal {
                        shoal_changes(&tx.as_source(), geometry, branch_roots(tx.graph()))?
                    } else {
                        plan_mindmap_command(
                            &tx.as_source(),
                            &policy,
                            &geometry,
                            &mut self.layout_scratch,
                            &MindmapCommand::ReflowOnSizeChange {
                                changed_nodes: vec![node],
                                anchor: (!self.topics).then_some(node),
                            },
                        )?
                        .changes
                    };
                    tx.apply_changes(&changes)?;
                }
                Ok(())
            });
        match outcome {
            Ok(_) => {
                self.rename = None;
                self.canvas.set_editing_node(None);
                self.canvas.engine.sync(&self.store);
                self.refresh_fold_layout();
                self.canvas
                    .animate_layout_from_rect_snapshot(&before, &self.store);
                self.status = "Renamed.".to_owned();
            }
            Err(error) => {
                self.suspend_rename();
                self.status = error.to_string();
            }
        }
    }

    fn overwrite_rename(&mut self, painter: &egui::Painter) {
        let Some(session) = &mut self.rename else {
            return;
        };
        if let Some(live) = session.edit.conflict().cloned() {
            session.edit.accept_live_as_baseline(live);
            self.commit_rename(true, painter);
        }
    }

    pub(crate) fn rename_banner(&mut self, ui: &mut Ui) {
        self.reconcile_rename();
        let Some(session) = &self.rename else { return };
        let edit = &session.edit;
        if edit.phase() != EditPhase::Suspended || session.needs_focus {
            return;
        }
        let node = edit.target();
        let missing = !self.store.graph().nodes.contains_key(&node);
        let conflict = edit.conflict();
        // The canvas normally consumes the next auto ID. Keep keyboard focus on it
        // when the banner inserts widgets ahead of it (including during F2 resume).
        let canvas_focused = ui.memory(|m| m.has_focus(ui.next_auto_id()));
        let (resume, overwrite, discard) = egui::Frame::new()
            .fill(ui.visuals().panel_fill)
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                let actions = ui
                    .horizontal_wrapped(|ui| {
                        ui.strong(if missing {
                            "Card deleted. Your draft is still available."
                        } else if conflict.is_some() {
                            "Title changed while editing."
                        } else {
                            "Rename paused."
                        });
                        let resume =
                            !missing && conflict.is_none() && ui.button("Resume editing").clicked();
                        let overwrite =
                            conflict.is_some() && ui.button("Overwrite live title").clicked();
                        if ui.button("Copy draft").clicked() {
                            ui.ctx().copy_text(edit.draft().clone());
                        }
                        (resume, overwrite, ui.button("Discard draft").clicked())
                    })
                    .inner;
                if let Some(live) = conflict {
                    ui.add(egui::Label::new(format!("Live title · {live}")).truncate());
                }
                ui.add(egui::Label::new(format!("Draft · {}", edit.draft())).truncate());
                actions
            })
            .inner;
        if canvas_focused {
            ui.memory_mut(|m| m.request_focus(ui.next_auto_id()));
        }
        if resume {
            self.start_rename(node);
        } else if overwrite {
            self.overwrite_rename(ui.painter());
        } else if discard {
            self.cancel_rename();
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
            ui.spacing_mut().item_spacing.x = 5.;
            let presets = egui::ComboBox::from_id_salt("study-preset")
                .selected_text(self.preset.label())
                .show_ui(ui, |ui| {
                    for preset in Preset::ALL {
                        if ui.selectable_label(self.preset == preset, preset.label()).clicked() {
                            self.set_preset(preset);
                        }
                    }
                });
            // Opening the popup blurs the editor one click before a preset is chosen.
            if presets.response.clicked() {
                self.suspend_rename();
            }
            for (label, mode) in StudyLayoutMode::tree_modes().into_iter()
                .chain([("Shoal DAG", StudyLayoutMode::Shoal)]) {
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
            if ui
                .button("Add Summary")
                .on_hover_text("Summarize adjacent siblings (Ctrl/Cmd+Shift+S or Shift+S)")
                .clicked()
            {
                self.add_summary();
            }
            if ui
                .button("Subtree Connector")
                .on_hover_text("Cycle subtree connectors (Ctrl/Cmd+Shift+B or Shift+C)")
                .clicked()
            {
                self.cycle_connector();
            }
            for (label, redo) in [("Undo", false), ("Redo", true)] {
                if ui.button(label).clicked() {
                    self.suspend_rename();
                    if if redo { self.store.redo() } else { self.store.undo() } {
                        self.canvas.engine.sync(&self.store);
                        self.refresh_fold_layout();
                        self.status = label.into();
                    }
                    self.reconcile_rename();
                }
            }
            if ui.button("Fit").clicked() {
                self.fit_layout(48.0, Some(ViewportTransition::millis(220)));
            }
            ui.add_enabled_ui(self.canvas.can_navigate_back(), |ui| {
                if ui
                    .button("Back")
                    .on_hover_text("Camera Back (Alt+Left)")
                    .clicked()
                {
                    self.reveal_return.clear();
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
                    self.reveal_return.clear();
                    self.canvas
                        .navigate_forward(Some(ViewportTransition::millis(220)));
                }
            });
            self.bookmark_controls(ui);
            ui.separator();
            self.search_box(ui);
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

    fn bookmark_controls(&mut self, ui: &mut Ui) {
        if self.canvas.engine.document_key() != Some(self.store.document_key()) {
            self.canvas.engine.sync(&self.store);
        }
        if ui.button("+ Bookmark").clicked() {
            let mut idx = self.canvas.bookmarks().len() + 1;
            while self.canvas.bookmark(&format!("View {idx}")).is_some() {
                idx += 1;
            }
            self.canvas.save_bookmark(format!("View {idx}"));
            self.status = format!("Saved camera bookmark View {idx}.");
        }
        if !self.canvas.bookmarks().is_empty() {
            ui.menu_button("Bookmarks", |ui| {
                let mut action = None;
                for bookmark in self.canvas.bookmarks() {
                    ui.horizontal(|ui| {
                        if ui.button(format!("Jump {}", bookmark.name)).clicked() {
                            action = Some((bookmark.name.clone(), false));
                        }
                        if ui.small_button("Remove").clicked() {
                            action = Some((bookmark.name.clone(), true));
                        }
                    });
                }
                if let Some((name, remove)) = action {
                    if remove {
                        self.canvas.remove_bookmark(&name);
                    } else {
                        self.reveal_return.clear();
                        self.canvas.goto_bookmark(
                            &self.store,
                            &name,
                            Some(ViewportTransition::millis(220)),
                        );
                        self.refresh_fold_layout();
                    }
                    ui.close();
                }
            });
        }
    }

    pub(crate) fn search_box(&mut self, ui: &mut Ui) {
        let resp = ui.add(
            TextEdit::singleline(&mut self.search_query)
                .desired_width(130.0)
                .hint_text(if self.topics {
                    "Search topics…"
                } else {
                    "Filter cards…"
                }),
        );
        if ui.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
            resp.request_focus();
        }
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
    }

    pub fn ui_canvas(&mut self, ctx: &Context, ui: &mut Ui) {
        self.render_canvas(ctx, ui);
    }

    pub(crate) fn render_canvas(&mut self, ctx: &Context, ui: &mut Ui) -> FlowCanvasResponse {
        self.rename_banner(ui);
        self.render_canvas_body(ctx, ui)
    }

    pub(crate) fn render_canvas_body(&mut self, ctx: &Context, ui: &mut Ui) -> FlowCanvasResponse {
        if let Some(menu) = &self.context_menu
            && menu.popup.should_close(ctx, &self.store)
        {
            self.context_menu = None;
        }
        let available = ui.available_size();
        let size = ViewSize::new(available.x, available.y);
        let resized = self.viewport_size != size;
        self.viewport_size = size;
        if self.topics && resized && size.is_positive_finite() && self.rename.is_none() {
            self.fit_topics(None);
        }
        self.refresh_emphasis();
        self.reveal_return.sync_document(self.store.document_key());
        let escape = || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        if self
            .rename
            .as_ref()
            .is_some_and(|s| s.edit.phase() != EditPhase::Active)
            && escape()
        {
            self.cancel_rename();
        }
        self.promote_rename();
        if !self.canvas.engine.has_active_gesture()
            && !self.canvas.has_text_selection(ctx)
            && self.rename.is_none()
            && self.context_menu.is_none()
            && self.canvas.active_external_drag().is_none()
            && ctx.memory(|m| m.focused().is_none() || m.has_focus(ui.next_auto_id()))
        {
            if ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Num0)
            }) {
                self.fit_layout(48., Some(ViewportTransition::FAST));
            }
            if !self.reveal_return.is_empty() && escape() {
                let policy = self.policy();
                if let Err(error) = self.reveal_return.pop_and_restore(
                    &self.store,
                    &mut self.canvas.engine,
                    &policy,
                    &mut self.layout_scratch,
                    None,
                ) {
                    self.status = error.to_string();
                }
            } else if (self.active_tag.is_some() || !self.search_query.is_empty()) && escape() {
                self.active_tag = None;
                self.search_query.clear();
                self.refresh_emphasis();
            } else if self.canvas.engine.view().focus_root().is_some() && escape() {
                self.canvas.set_focus_root(&self.store, None);
                self.refresh_fold_layout();
            }
        }
        let composing = self.handle_keys(ctx, ui.next_auto_id());
        let drop_target = if self.canvas.engine.captured_button().is_some()
            || self.canvas.active_external_drag().is_some()
        {
            self.canvas
                .engine
                .presentation(&self.store)
                .drop_preview
                .and_then(|drop| drop.target_node)
        } else {
            None
        };
        let note_size = self.note_size();
        let theme = &self.theme;
        let dark = self.dark;
        let active_tag = self.active_tag.clone();
        let mut clicked_tag: Option<String> = None;
        let mut hovered_fold = None;
        let mut clicked_fold: Option<NodeId> = None;
        let mut rename_commit: Option<bool> = None;
        let mut editor_mounted = false;
        let mut overlay_action: Option<StudyOverlayAction> = None;
        let policy = self.policy();
        let rename = &mut self.rename;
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
                let accent = card.accent.color(dark);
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

            let (style, underline) =
                theme.resolve_node_style_for_node(store, &mut self.palette.borrow_mut(), node.id);
            let accent = color(style.accent);
            let surface = color(style.fill).gamma_multiply(alpha);
            let text_col = color(style.text).gamma_multiply(alpha);
            let muted_col = if style.fill == theme.palette.root_fill {
                text_col.gamma_multiply(0.85)
            } else {
                color(theme.palette.text_secondary).gamma_multiply(alpha)
            };
            let border_col = if nc.item.selected || nc.item.hovered {
                accent
            } else {
                color(style.border)
            }
            .gamma_multiply(alpha);
            let title_size = (style.font_size_px * zoom).max(5.0);
            let mut edit_title = |ui: &mut Ui, nc: &mut NodeRenderContext<'_>, rect: Rect| {
                let Some(session) = rename.as_mut().filter(|s| s.edit.target() == nc.id()) else {
                    return;
                };
                // Removing the recovery banner changes auto IDs on the next frame.
                let id = egui::Id::unique(("study-rename", session.edit.document(), nc.id()));
                let edit = ui.put(
                    rect,
                    TextEdit::singleline(session.edit.draft_mut())
                        .id(id)
                        .font(FontId::proportional(title_size.max(10.0)))
                        .desired_width(rect.width()),
                );
                nc.nodrag_response(&edit);
                if !ui.is_sizing_pass() {
                    editor_mounted = true;
                    if session.needs_focus {
                        edit.request_focus();
                        session.needs_focus = false;
                    } else if edit.lost_focus() && composing {
                        edit.request_focus();
                        session.needs_focus = true;
                    } else if !edit.has_focus() && !composing {
                        rename_commit = Some(!ui.input(|i| i.key_pressed(Key::Escape)));
                    } else if !composing && ui.input(|i| i.key_pressed(Key::Escape)) {
                        rename_commit = Some(false);
                    }
                }
            };

            if self.topics || style.shape != NodeShape::Card {
                let width = nc.item.screen_size.width;
                let pad = vec2(style.padding_x_px, style.padding_y_px) * zoom;
                // A leaf can acquire children without changing its authored width.
                let fold = nc.has_branch_children()
                    && nc.item.lod == NodeLod::Full
                    && (!self.topics
                        || styles::topic_size(ui.painter(), &card.title, style, true).width * zoom
                            <= width + 1.);
                let badge = if fold { 20.0 * zoom } else { 0.0 };
                let available = (width - 2.0 * pad.x - badge).max(1.0);
                let title = ui.painter().layout(
                    card.title.clone(),
                    FontId::proportional(title_size),
                    text_col,
                    available,
                );
                let height = if nc.item.accepts_canonical_measurement()
                    && node.sizing.height.fixed_value().is_none()
                {
                    title.size().y + 2.0 * pad.y
                } else {
                    nc.item.screen_size.height
                };
                let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
                if !matches!(style.shape, NodeShape::Underline | NodeShape::Borderless) {
                    let radius = if style.shape == NodeShape::Pill {
                        height * 0.5
                    } else {
                        style.radius_px * zoom
                    };
                    let stroke = if nc.item.selected {
                        2.0
                    } else {
                        style.border_width_px * zoom
                    };
                    ui.painter().rect(
                        rect,
                        radius.round() as u8,
                        surface,
                        Stroke::new(stroke, border_col),
                        StrokeKind::Inside,
                    );
                    if style.shape == NodeShape::Card {
                        let inset = style.padding_x_px * zoom;
                        ui.painter().hline(
                            rect.left() + inset..=rect.right() - inset,
                            rect.top() + 4.0 * zoom,
                            Stroke::new(2.5 * zoom, accent.gamma_multiply(alpha)),
                        );
                    }
                } else {
                    let highlighted =
                        nc.item.selected || nc.item.hovered || drop_target == Some(node.id);
                    styles::paint_flat_card(
                        ui.painter(),
                        rect,
                        nc.item.lod,
                        accent.gamma_multiply(alpha),
                        highlighted,
                        underline,
                    );
                }
                if nc.item.lod == NodeLod::Overview {
                    return;
                }
                let content = Rect::from_min_size(
                    rect.min + pad,
                    vec2(available, (height - 2.0 * pad.y).max(1.0)),
                );
                if nc.is_editing() {
                    edit_title(ui, nc, content);
                } else {
                    ui.painter()
                        .galley(content.center() - title.size() * 0.5, title, text_col);
                }
                if fold {
                    let hidden = nc
                        .item
                        .collapsed
                        .then_some(nc.item.collapsed_descendant_count);
                    let width = if hidden.is_some() { 26. } else { 17. };
                    let center = pos2(rect.right() - pad.x - 7.0 * zoom, rect.center().y);
                    let hit = Rect::from_center_size(center, vec2(width, 17.) * zoom);
                    let response = ui.interact(hit, ui.scope_id().with("fold"), Sense::click());
                    nc.nodrag_response(&response);
                    if response.hovered() {
                        hovered_fold = Some((nc.id(), hit));
                    }
                    ui.painter().add(crate::fold_mark(
                        ui.painter(),
                        hit,
                        accent,
                        hidden,
                        response.hovered(),
                    ));
                    if response.clicked() {
                        clicked_fold = Some(nc.id());
                    }
                }
                return;
            }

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
                    let pad_x = (style.padding_x_px * zoom).round().max(3.0);
                    let pad_y = (style.padding_y_px * zoom).round().max(3.0);
                    let radius = (style.radius_px * zoom).round() as u8;
                    egui::Frame::new()
                        .fill(surface)
                        .stroke(Stroke::new(
                            if nc.item.selected { 2.0 } else { 1.0 },
                            border_col,
                        ))
                        .corner_radius(radius)
                        .inner_margin(egui::Margin::symmetric(pad_x as i8, pad_y as i8))
                        .show(ui, |ui| {
                            ui.set_width((w - (pad_x + 1.0) * 2.0).max(40.0));
                            // Inset rounded accent pill (zero corner bleed).
                            let (bar_rect, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), (3.5 * zoom).max(2.0)),
                                Sense::hover(),
                            );
                            ui.painter()
                                .rect_filled(bar_rect, 2, accent.gamma_multiply(alpha));
                            ui.add_space((4.0 * zoom).max(1.5));

                            if nc.is_editing() {
                                let (rect, _) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), title_size * 1.5),
                                    Sense::hover(),
                                );
                                edit_title(ui, nc, rect);
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    nc.label(
                                        ui,
                                        RichText::new(&card.title)
                                            .size(title_size)
                                            .strong()
                                            .color(text_col),
                                    );
                                    if !card.citation.is_empty() {
                                        nc.label(
                                            ui,
                                            RichText::new(&card.citation)
                                                .size((9.0 * zoom).max(4.5))
                                                .color(muted_col),
                                        );
                                    }
                                });
                            }

                            if !card.excerpt.is_empty() {
                                ui.add_space((3.0 * zoom).max(1.0));
                                egui::Frame::new()
                                    .fill(accent.gamma_multiply(alpha * 0.10))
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
                                            .color(if is_on {
                                                Color32::WHITE
                                            } else {
                                                color(theme.palette.text_secondary)
                                            }),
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
                                    let hidden = nc
                                        .item
                                        .collapsed
                                        .then_some(nc.item.collapsed_descendant_count);
                                    let width = if hidden.is_some() { 32. } else { 18. };
                                    let (hit, fold_resp) = ui.allocate_exact_size(
                                        vec2(width, 18.) * zoom,
                                        Sense::click(),
                                    );
                                    nc.nodrag_response(&fold_resp);
                                    if fold_resp.hovered() {
                                        hovered_fold = Some((nc.id(), hit));
                                    }
                                    ui.painter().add(crate::fold_mark(
                                        ui.painter(),
                                        hit,
                                        accent,
                                        hidden,
                                        fold_resp.hovered(),
                                    ));
                                    if fold_resp.clicked() {
                                        clicked_fold = Some(nc.item.id);
                                    }
                                }
                            });
                        });
                }
            }
        };

        // Keep screen-space strokes from obscuring the smaller topic titles at fit zoom.
        let stroke_scale = self.canvas.engine.viewport().zoom.clamp(0.4, 1.0);
        let mut edge_style = |store: &StudyStore, target| {
            let mut style = styles::edge_style(&self.palette, theme, store, target);
            if self.topics && stroke_scale < 1.0 {
                style.width = style.width.map(|w| (w * stroke_scale).max(1.0));
                style.end_width = style.end_width.map(|w| (w * stroke_scale).max(1.0));
                style.marker_scale = Some(stroke_scale);
            }
            style
        };
        let mut minimap_style = |store: &StudyStore, target: MiniMapNodeTarget| {
            MiniMapNodeStyle::default().with_fill(color(
                styles::node_style(&self.palette, theme, store, target.node).accent,
            ))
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
        if !self.topics {
            callbacks.selection_overlay =
                Some(ScreenOverlay::new(vec2(230.0, 30.0), &mut sel_overlay));
        }

        let release = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
        let before = release.then(|| self.canvas.capture_layout_rect_snapshot(&self.store));
        let geometry = if release {
            LayoutGeometry::sizes_from_view(self.canvas.engine.view())
        } else {
            LayoutGeometry::default()
        };
        let mut added = None;
        let painter = ui.painter().clone();
        let mut handler = |store: &mut StudyStore, request: DropRequest| {
            let external = request.external_payload_id.is_some();
            let outcome = commit_drop(
                store,
                &policy,
                &geometry,
                request,
                self.spawn_counter + 1,
                note_size,
                |store, card| {
                    let style = styles::node_style(&self.palette, theme, store, card.id);
                    if self.topics {
                        styles::topic_size(&painter, &card.data.title, style, true)
                    } else {
                        styles::measure_card(&painter, card, style, &geometry)
                    }
                },
            );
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
        if self.theme_layout_pending {
            self.settle_pass = 2;
            self.apply_layout(self.layout_mode);
            self.status = format!("Applied {}.", self.preset.label());
            ctx.request_discard("Apply measured theme layout");
        } else if self.settle_pass < 2 && resp.response.rect.width() > 64.0 {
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
                self.fit_layout(46., None);
            }
            self.settle_pass += 1;
            if self.settle_pass == 2 {
                ctx.request_discard("Fit measured cards");
            }
        }

        // The adapter may clear editing_node before the old TextEdit gets a blur pass.
        // Defer blur while the pointer is down so toolbar history wins on release.
        if let Some(session) = &mut self.rename
            && session.edit.phase() == EditPhase::Active
        {
            let blurred =
                !editor_mounted || self.canvas.editing_node() != Some(session.edit.target());
            if let Some(commit) = rename_commit.or_else(|| blurred.then_some(true)) {
                if commit && ctx.input(|i| i.pointer.any_down()) {
                    self.canvas.set_editing_node(None);
                } else {
                    self.commit_rename(commit, ui.painter());
                    if ctx.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Escape)) {
                        resp.response.request_focus();
                    }
                    ctx.request_discard("Finish inline edit");
                }
            }
        }
        if let Some(tag) = clicked_tag {
            self.active_tag = if self.active_tag.as_deref() == Some(tag.as_str()) {
                None
            } else {
                Some(tag)
            };
            self.refresh_emphasis();
        }
        if let Some((id, rect)) = hovered_fold {
            crate::fold_tooltip(ui, self.canvas.engine.view(), id, rect);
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
                CanvasEvent::ViewportChanged {
                    origin: jellyflow::ChangeOrigin::User,
                    ..
                }
                | CanvasEvent::SelectionChanged {
                    origin: jellyflow::ChangeOrigin::User,
                    ..
                } => self.reveal_return.clear(),
                CanvasEvent::EditRequested(node) | CanvasEvent::NodeDoubleClicked { node, .. } => {
                    self.start_rename(*node);
                    ctx.request_discard("Mount inline editor");
                }
                CanvasEvent::NodeFoldToggled {
                    node,
                    view_local: true,
                    ..
                } if self.topics => {
                    self.changed_topic_folds.insert(*node);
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
            if clicked {
                self.fit_layout(46.0, Some(ViewportTransition::FAST));
            }
        }
        if let Some(menu) = resp.context_menu() {
            let pos = resp.response.rect.min + vec2(menu.view_pos.x, menu.view_pos.y);
            let card = match menu.target {
                HitTarget::Node(id) | HitTarget::Resize(id, _) | HitTarget::Connect(id, _) => self
                    .store
                    .graph()
                    .nodes
                    .get(&id)
                    .map(|n| (id, n.data.title.clone())),
                _ => None,
            };
            self.context_menu = Some(StudyMenu {
                popup: crate::CanvasMenu { request: menu, pos },
                card,
            });
        }

        // Dismiss actions for a renamed card while allowing unrelated document edits.
        self.context_menu = self.context_menu.take().filter(|menu| {
            menu.popup.valid(&self.store)
                && menu
                    .card
                    .as_ref()
                    .is_none_or(|(id, title)| self.store.graph().nodes[id].data.title == *title)
        });
        if let Some(open) = &self.context_menu {
            let crate::CanvasMenu { request: menu, pos } = open.popup;
            let card_id = open.card.as_ref().map(|(id, _)| *id);
            let mut close = false;
            egui::Area::new(ui.make_persistent_id("study-context-menu"))
                .order(Order::Foreground)
                .fixed_pos(pos)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(150.0);
                        match card_id {
                            Some(nid) => {
                                let card = &self.store.graph().nodes[&nid];
                                let editable = !card.is_container && !card.data.is_frame;
                                if editable && ui.button("Rename (F2)").clicked() {
                                    self.start_rename(nid);
                                    close = true;
                                }
                                if editable && ui.button("Toggle Fold (F)").clicked() {
                                    self.toggle_fold(nid);
                                    close = true;
                                }
                                if editable && ui.button("Focus Subtree").clicked() {
                                    self.canvas.set_focus_root(&self.store, Some(nid));
                                    self.refresh_fold_layout();
                                    self.fit_layout(48.0, Some(ViewportTransition::millis(220)));
                                    close = true;
                                }
                                if ui.button("Exit Focus").clicked() {
                                    self.canvas.set_focus_root(&self.store, None);
                                    self.refresh_fold_layout();
                                    close = true;
                                }
                            }
                            None => {
                                if self.topics && ui.button("Add Topic Here").clicked() {
                                    let mut node = StudyCard::topic("New topic");
                                    node.pos = menu.canvas_pos;
                                    node.sizing = NodeSizing::fixed_size(self.note_size());
                                    if let Ok(id) = self.store.add_node(node) {
                                        self.canvas.select_node(&self.store, Some(id));
                                        self.start_rename(id);
                                    }
                                    close = true;
                                }
                                if !self.topics && ui.button("Add Study Card Here").clicked() {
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
                                    self.fit_layout(48.0, Some(ViewportTransition::millis(220)));
                                    close = true;
                                }
                            }
                        }
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                });
            if close {
                self.context_menu = None;
            }
        }
        self.refresh_emphasis();
        if self.canvas.engine.needs_tick() {
            ctx.request_repaint();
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

fn branch_roots(graph: &StudyGraph) -> Vec<NodeId> {
    let parents: BTreeSet<_> = graph
        .nodes
        .values()
        .filter_map(Node::hierarchy_parent)
        .collect();
    parents
        .into_iter()
        .filter(|id| graph.nodes[id].hierarchy_parent().is_none())
        .collect()
}

fn shoal_changes(
    source: &impl jellyflow::GraphSource,
    geometry: LayoutGeometry,
    roots: Vec<NodeId>,
) -> Result<Vec<GraphChange>, jellyflow_layout::LayoutError> {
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
    Ok(layout(source, &request)?.into_changes(source, &LayoutApplyOptions::geometry()))
}

fn apply_mindmap_layout(
    store: &mut StudyStore,
    view: Option<&CanvasView>,
    mode: StudyLayoutMode,
) -> bool {
    layout_with_sizes(store, view, mode, mode.policy(), &[])
}

pub(crate) fn layout_with_sizes(
    store: &mut StudyStore,
    view: Option<&CanvasView>,
    mode: StudyLayoutMode,
    policy: MindmapPolicy,
    sizes: &[(NodeId, CanvasSize)],
) -> bool {
    let geometry = view
        .map(LayoutGeometry::sizes_from_view)
        .unwrap_or_default()
        .with_default_node_size(policy.default_card_size);
    let roots = branch_roots(store.graph());
    let offsets: Vec<_> = store
        .graph()
        .nodes
        .values()
        .filter(|node| node.branch_offset != CanvasPoint::default())
        .map(|node| GraphChange::SetBranchOffset {
            node: node.id,
            offset: CanvasPoint::default(),
        })
        .collect();
    let result = store.try_transaction_receipt::<jellyflow_mindmap::MindmapError>(|tx| {
        for &(id, size) in sizes {
            tx.resize_node(id, NodeSizing::fixed_size(size))?;
        }
        tx.apply_changes(&offsets)?;
        let source = tx.as_source();
        let changes = if mode == StudyLayoutMode::Shoal {
            shoal_changes(&source, geometry.clone(), roots)?
        } else {
            // Radial packing translates components, so exclude loose cards and frame members.
            let command = if matches!(mode, StudyLayoutMode::Radial(_)) {
                MindmapCommand::ReflowOnSizeChange {
                    changed_nodes: roots,
                    anchor: None,
                }
            } else {
                MindmapCommand::TidyAllForest {
                    clear_manual_offsets: false,
                    rebalance_wings: false,
                }
            };
            plan_mindmap_command(
                &source,
                &policy,
                &geometry,
                &mut LayoutScratch::default(),
                &command,
            )?
            .changes
        };
        tx.apply_changes(&changes)?;
        // Keep the synthesis frame and its free notes above the outermost ring.
        let graph = tx.graph();
        if let Some(frame) = graph.nodes.values().find(|n| n.data.is_frame)
            && let Some(top) = graph
                .nodes
                .values()
                .filter(|n| !n.is_container && n.container.is_none())
                .map(|n| n.pos.y)
                .min_by(f32::total_cmp)
        {
            let size = frame.sizing.resolve(
                geometry.node_sizes.get(&frame.id).copied(),
                policy.default_card_size,
            );
            let dy = top - 48.0 - size.height - frame.pos.y;
            if dy.abs() > 0.5 {
                let moves = graph
                    .nodes
                    .values()
                    .filter(|n| {
                        n.id == frame.id
                            || (n.container == Some(frame.id) && n.hierarchy_parent().is_none())
                    })
                    .map(|n| (n.id, n.pos + CanvasPoint::new(0.0, dy)))
                    .collect();
                tx.apply_changes(&[GraphChange::MoveNodes(moves)])?;
            }
        }
        Ok(())
    });
    matches!(result, Ok(ApplyOutcome::Applied(_)))
}
