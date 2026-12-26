mod cards;
mod drop;
mod editing;
mod history;
mod input;
mod layout;
mod overlays;
mod rename;
mod render;
mod search;
mod seed;
mod store;
pub(crate) mod styles;
mod toolbar;

#[cfg(test)]
mod parity;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod showcase;

use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};

use egui::{
    Align2, Color32, Context, FontId, Key, Order, Rect, RichText, Sense, Stroke, StrokeKind,
    TextEdit, Ui, pos2, vec2,
};
use jellyflow::{
    ApplyOutcome, BranchLayoutMode, BranchSide, CanvasEvent, CanvasPoint, CanvasProfile,
    CanvasSize, CanvasView, DocumentStamp, DropCommitOutcome, DropIntent, DropMergeMode,
    DropPreview, DropRequest, Edge, EdgeKind, EdgeRoute, EditPhase, EditReconcile, EditSession,
    EmphasisMode, ExternalDragPayload, Graph, GraphChange, GraphPolicy, GraphRevisions,
    GraphSource, GraphStore, HitTarget, LayoutSnapshot, Node, NodeEmphasis, NodeId, NodeLod,
    NodeSizing, RevealOptions, RevealReturnStack, TextDragPolicy, ViewSize, ViewportTransition,
};
use jellyflow_egui::{
    CanvasAppearance, CanvasTheme, EdgeStyle, EdgeStyleTarget, FlowCanvasCallbacks,
    FlowCanvasResponse, FlowCanvasState, ImeState, MiniMapNodeStyle, MiniMapNodeTarget,
    MiniMapPlacement, NodeRenderContext, ScreenOverlay, SelectionOverlayContext,
};
use jellyflow_layout::{
    ContainerFitMode, ContainerFitOptions, GroupPadding, LayoutAlgorithm, LayoutApplyOptions,
    LayoutGeometry, LayoutRequest, LayoutScope, LayoutScratch, LayoutSpacing, ShoalOptions,
    layout as solve_layout,
};
use jellyflow_mindmap::{
    BranchPaletteCache, CollectorTarget, MindmapCommand, MindmapLayout, MindmapPolicy,
    MindmapRadialOptions, MindmapTheme, NodeShape, ReflowPolicy, plan_ghost_slot,
    plan_mindmap_command, pop_reveal_return_compacted, reveal_node_compacted,
};

use self::drop::{EXCERPT, commit_drop};
pub(crate) use self::history::HISTORY_LIMIT;
use self::history::{Edit, Presentation};
pub(crate) use self::layout::layout_with_sizes;
use self::layout::{apply_mindmap_layout, branch_roots, shoal_changes};
use self::seed::build_seed_study_store;
pub(crate) use self::store::StudyStore;
use self::styles::{Preset, color};

const COMPACT_ZOOM: f32 = 0.45;
const OVERVIEW_ZOOM: f32 = 0.24;

// Store relation annotations directly on the authored edge's typed payload so
// parallel links stay distinct and reconnect/merge keep provenance automatically.
#[derive(Debug, Clone, PartialEq)]
struct Attachment {
    slot: Option<usize>,
    position: CanvasPoint,
    card: Option<NodeId>,
    title: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StudyEdge {
    pub tag: String,
    attachments: Vec<Attachment>,
}

impl From<&str> for StudyEdge {
    fn from(tag: &str) -> Self {
        Self {
            tag: tag.into(),
            attachments: Vec::new(),
        }
    }
}

pub(crate) type StudyGraph = Graph<StudyCard, StudyEdge, ()>;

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
    Radial(MindmapRadialOptions),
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
        policy.layout = match self {
            Self::Bilateral => MindmapLayout::Bilateral,
            Self::TopDown => MindmapLayout::TopDown,
            Self::Radial(options) => MindmapLayout::Radial(options),
            Self::Outline => MindmapLayout::IndentOutline,
            Self::Right | Self::Shoal => MindmapLayout::Right,
        };
        policy.default_card_size = CanvasSize::new(240.0, 136.0);
        let (nodesep, ranksep) = if self == Self::Outline {
            (22.0, 52.0)
        } else {
            (28.0, 68.0)
        };
        policy.spacing = if policy.layout.is_radial() {
            LayoutSpacing::default()
        } else {
            LayoutSpacing {
                nodesep,
                ranksep,
                edgesep: 22.0,
            }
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
    before_preedit: Option<String>,
}

struct StudyMenu {
    popup: crate::CanvasMenu,
    card: Option<(NodeId, String)>,
}

struct FilterKey {
    query: String,
    tag: Option<String>,
    stamp: DocumentStamp,
}

pub struct StudyScene {
    pub store: StudyStore,
    pub canvas: FlowCanvasState,
    pub dark: bool,
    pub(crate) preset: Preset,
    pub(crate) theme: MindmapTheme,
    pub(crate) normal_theme: CanvasTheme,
    pub(crate) palette: RefCell<BranchPaletteCache>,
    topics: bool,
    pub(crate) changed_topic_folds: BTreeSet<NodeId>,
    viewport_size: ViewSize,
    reveal_return: RevealReturnStack,
    rename: Option<Rename>,
    other_widget_focused: bool,
    filter_key: Option<FilterKey>,
    matches: Vec<NodeId>,
    peek: Option<NodeId>,
    theme_layout_pending: bool,
    pub layout_mode: StudyLayoutMode,
    pub search_query: String,
    pub active_tag: Option<String>,
    pub status: String,

    context_menu: Option<StudyMenu>,
    settle_pass: u8,
    spawn_counter: u32,
    collector: Option<CollectorTarget>,
    pub(crate) undo: VecDeque<Edit>,
    pub(crate) redo: Vec<Edit>,
    previous: Presentation,
    folded: BTreeSet<NodeId>,
    revisions: GraphRevisions,
    history_document: jellyflow::DocumentKey,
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
        editor.set_preset(Preset::Organic);
        editor
    }

    fn with_store(store: StudyStore, dark: bool, topics: bool) -> Self {
        let preset = Preset::Study;
        let mut theme = preset.theme();
        if dark {
            theme.palette = jellyflow_mindmap::ColorPalette::midnight_dark();
        }
        let mut appearance = crate::canvas_appearance();
        styles::apply_theme(&mut appearance, &theme);

        let mut profile = CanvasProfile::mindmap();
        profile.scene.minimap.placement = if topics {
            MiniMapPlacement::Hidden
        } else {
            MiniMapPlacement::BottomRight
        };
        profile.scene.summary_bracket_shape = preset.bracket_shape();
        profile.scene.minimap.size = ViewSize::new(160., 102.);
        profile.connection.node_body_connect_modifier =
            jellyflow::NodeBodyConnectModifier::AltShift;
        profile.text = TextDragPolicy::SelectWhenSelected;
        profile.scene.structural_connectors = theme.structural_connector_mode();
        profile.drop.orientation = theme.layout().branch_layout_mode();
        if !topics {
            profile
                .drop
                .set_edge_drop_mode(jellyflow::EdgeDropMode::Attach);
        }
        profile.drop.merge_mode = DropMergeMode::AltOnly;
        profile.scene.compact_zoom = Some(COMPACT_ZOOM);
        profile.scene.overview_zoom = Some(OVERVIEW_ZOOM);
        profile.scene.include_unmeasured_offscreen = true;
        profile.scene.include_unlabeled_edge_labels = true;
        let canvas = FlowCanvasState::new(profile)
            .with_context_menu(true)
            .with_appearance(appearance);

        Self {
            history_document: store.document_key(),
            revisions: store.revisions(),
            previous: Presentation { preset, layout: StudyLayoutMode::Bilateral },
            folded: BTreeSet::new(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            store,
            topics,
            changed_topic_folds: BTreeSet::new(),
            normal_theme: canvas.appearance.theme.clone(),
            canvas,
            dark,
            preset,
            theme,
            theme_layout_pending: false,
            palette: Default::default(),
            viewport_size: ViewSize::default(),
            reveal_return: RevealReturnStack::default(),
            rename: None,
            other_widget_focused: false,
            filter_key: None,
            matches: vec![],
            peek: None,
            layout_mode: StudyLayoutMode::Bilateral,
            search_query: String::new(),
            active_tag: None,
            status: "Enter adds a sibling, Tab adds a child, Shift+Tab outdents. F2 renames a card. Alt-drop to merge.".to_owned(),

            context_menu: None,
            settle_pass: if topics { 2 } else { 0 },
            spawn_counter: 0,
            collector: None,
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
        styles::apply_theme(&mut self.canvas.appearance, &self.theme);
        self.normal_theme.clone_from(&self.canvas.appearance.theme);
    }

    pub(crate) fn set_preset(&mut self, preset: Preset) {
        self.suspend_rename();
        let theme = preset.theme();
        let palette_only = self.theme.skeleton == theme.skeleton;
        self.preset = preset;
        self.theme = theme;
        self.dark = self.theme.palette.surface.dark;
        styles::apply_theme(&mut self.canvas.appearance, &self.theme);
        self.normal_theme.clone_from(&self.canvas.appearance.theme);
        if palette_only {
            return;
        }
        self.layout_mode = match self.theme.layout() {
            MindmapLayout::Radial(options) => StudyLayoutMode::Radial(options),
            MindmapLayout::TopDown => StudyLayoutMode::TopDown,
            MindmapLayout::IndentOutline => StudyLayoutMode::Outline,
            MindmapLayout::Right => StudyLayoutMode::Right,
            _ => StudyLayoutMode::Bilateral,
        };
        let mut profile = *self.canvas.engine.profile();
        profile.scene.structural_connectors = self.theme.structural_connector_mode();
        profile.scene.summary_bracket_shape = preset.bracket_shape();
        profile.drop.orientation = self.theme.layout().branch_layout_mode();
        // Take a full measurement pass even when the previous theme fitted at compact zoom.
        profile.scene.compact_zoom = None;
        profile.scene.overview_zoom = None;
        self.reveal_return.clear();
        self.canvas.reset_profile_preserving_view(profile);
        if self.topics {
            return;
        }
        self.theme_layout_pending = true;
    }

    pub(crate) fn leave_scene(&mut self) {
        self.suspend_rename();
        self.cancel_peek();
    }

    fn lod(&self) -> NodeLod {
        self.canvas
            .engine
            .profile()
            .scene
            .layout_options(ViewSize::default())
            .resolve_lod(self.canvas.engine.viewport().zoom)
    }
}
