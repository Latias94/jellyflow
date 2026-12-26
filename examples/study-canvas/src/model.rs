//! Domain data model and pre-populated reading + spatial mindmap study workspace.

mod layout;
mod store;
mod theme;

use std::collections::{BTreeMap, BTreeSet};

use gpui_kit::{Hsla, hsla};
use jellyflow::{
    BranchSide, CanvasPoint, CanvasProfile, CanvasSize, DropMergeMode, Edge, EdgeAnchor, EdgeId,
    EdgeKind, EdgeMarkerKind, EdgeRoute, Graph, Node, NodeId, NodeSizing,
};
use jellyflow_mindmap::MindmapTheme;

pub use layout::{ActiveLayout, StudyLayout, apply_geometry_changes};
pub use store::StudyStore;
pub use theme::{StudyPreset, color, edge_style, node_style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasMode {
    SpatialHypertext,
    Mindmap,
}

impl CanvasMode {
    // Measure the entire seed before fitting it, even when fit would trigger compact LOD.
    pub fn measurement_profile(self, theme: &MindmapTheme) -> CanvasProfile {
        let mut profile = self.profile(theme);
        profile.scene.compact_zoom = None;
        profile.scene.overview_zoom = None;
        profile.scene.include_unmeasured_offscreen = true;
        profile
    }

    pub fn profile(self, theme: &MindmapTheme) -> CanvasProfile {
        let mut profile = match self {
            Self::SpatialHypertext => {
                let mut profile = CanvasProfile::spatial_hypertext();
                profile.scene = CanvasProfile::mindmap().scene;
                profile
            }
            Self::Mindmap => {
                let mut profile = CanvasProfile::mindmap();
                // The explicit Alt gesture authorizes merging a selection of cards.
                profile.drop.merge_mode = DropMergeMode::AltOnly;
                profile.drop.single_node_merge_only = false;
                profile
            }
        };
        profile
            .drop
            .set_edge_drop_mode(jellyflow::EdgeDropMode::Attach);
        profile.drop.external_allow_edge_attach = true;
        profile.text = jellyflow::TextDragPolicy::SelectWhenSelected;
        profile.bindings.context_menu = true;
        profile.connection.default_port_edge_kind = EdgeKind::Reference;
        profile.connection.node_body_connect_modifier =
            jellyflow::NodeBodyConnectModifier::AltShift;
        profile.scene.side_anchor_fan_out = jellyflow::SideAnchorFanOutPolicy::balanced();
        profile.scene.structural_connectors = theme.structural_connector_mode();
        profile.scene.summary_bracket_shape = match theme.skeleton.branch.color_mode {
            jellyflow_mindmap::BranchColorMode::ByDepth => {
                jellyflow::SummaryBracketShape::SquareBracket
            }
            jellyflow_mindmap::BranchColorMode::Monochrome => {
                jellyflow::SummaryBracketShape::StraightBar
            }
            _ => jellyflow::SummaryBracketShape::CurlyBrace,
        };
        profile.scene.lod_hysteresis = 0.04;
        profile.scene.keep_selected_full_lod = true;
        // The 34% and 18% demo states must cross the descending hysteresis thresholds.
        profile.scene.compact_zoom = Some(0.39);
        profile.scene.overview_zoom = Some(0.23);
        profile.drop.orientation = theme.layout().branch_layout_mode();
        profile
    }
}

/// Semantic color category for study cards and reader highlight stripes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccentColor {
    Indigo,
    Teal,
    Amber,
    Rose,
    Violet,
    Emerald,
}

impl AccentColor {
    #[must_use]
    pub fn stripe(self, dark: bool) -> Hsla {
        match (self, dark) {
            // Soft editorial periwinkle (Cluster I)
            (Self::Indigo, false) => hsla(0.63, 0.52, 0.50, 1.0),
            (Self::Indigo, true) => hsla(0.63, 0.72, 0.72, 1.0),
            // Soft seafoam teal (Cluster III)
            (Self::Teal, false) => hsla(0.49, 0.50, 0.35, 1.0),
            (Self::Teal, true) => hsla(0.49, 0.60, 0.62, 1.0),
            // Soft warm amber (Reader highlight)
            (Self::Amber, false) => hsla(0.09, 0.68, 0.44, 1.0),
            (Self::Amber, true) => hsla(0.09, 0.78, 0.64, 1.0),
            // Soft warm pastel coral (Cluster II)
            (Self::Rose, false) => hsla(0.025, 0.56, 0.52, 1.0),
            (Self::Rose, true) => hsla(0.025, 0.72, 0.70, 1.0),
            // Soft cool indigo-slate (Cluster IV)
            (Self::Violet, false) => hsla(0.62, 0.24, 0.44, 1.0),
            (Self::Violet, true) => hsla(0.64, 0.48, 0.72, 1.0),
            // Soft botanical sage
            (Self::Emerald, false) => hsla(0.42, 0.46, 0.37, 1.0),
            (Self::Emerald, true) => hsla(0.42, 0.58, 0.60, 1.0),
        }
    }

    #[must_use]
    pub fn frame_fill(self, dark: bool) -> Hsla {
        match (self, dark) {
            (Self::Indigo, false) => hsla(0.63, 0.85, 0.965, 0.94),
            (Self::Indigo, true) => hsla(0.63, 0.34, 0.16, 0.76),
            (Self::Teal, false) => hsla(0.48, 0.54, 0.945, 0.94),
            (Self::Teal, true) => hsla(0.48, 0.32, 0.15, 0.76),
            (Self::Rose, false) => hsla(0.03, 0.76, 0.96, 0.94),
            (Self::Rose, true) => hsla(0.025, 0.32, 0.165, 0.76),
            (Self::Violet, false) => hsla(0.61, 0.34, 0.955, 0.94),
            (Self::Violet, true) => hsla(0.62, 0.22, 0.165, 0.76),
            (Self::Amber, false) => hsla(0.10, 0.76, 0.955, 0.94),
            (Self::Amber, true) => hsla(0.10, 0.30, 0.16, 0.76),
            (Self::Emerald, false) => hsla(0.42, 0.52, 0.95, 0.94),
            (Self::Emerald, true) => hsla(0.42, 0.28, 0.155, 0.76),
        }
    }

    #[must_use]
    pub fn frame_border(self, dark: bool) -> Hsla {
        match (self, dark) {
            (Self::Indigo, false) => hsla(0.63, 0.66, 0.83, 1.0),
            (Self::Indigo, true) => hsla(0.63, 0.42, 0.34, 0.85),
            (Self::Teal, false) => hsla(0.48, 0.44, 0.74, 1.0),
            (Self::Teal, true) => hsla(0.48, 0.38, 0.32, 0.85),
            (Self::Rose, false) => hsla(0.03, 0.60, 0.82, 1.0),
            (Self::Rose, true) => hsla(0.025, 0.40, 0.35, 0.85),
            (Self::Violet, false) => hsla(0.61, 0.28, 0.82, 1.0),
            (Self::Violet, true) => hsla(0.62, 0.26, 0.34, 0.85),
            (Self::Amber, false) => hsla(0.10, 0.60, 0.80, 1.0),
            (Self::Amber, true) => hsla(0.10, 0.38, 0.33, 0.85),
            (Self::Emerald, false) => hsla(0.42, 0.44, 0.76, 1.0),
            (Self::Emerald, true) => hsla(0.42, 0.36, 0.32, 0.85),
        }
    }

    #[must_use]
    pub fn tint(self, dark: bool) -> Hsla {
        let base = self.stripe(dark);
        Hsla {
            a: if dark { 0.18 } else { 0.11 },
            ..base
        }
    }

    #[must_use]
    pub fn pill_bg(self, dark: bool) -> Hsla {
        let base = self.stripe(dark);
        Hsla {
            a: if dark { 0.22 } else { 0.13 },
            ..base
        }
    }
}

/// Source provenance entry linking a study card back to a specific reader passage and citation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcerptSource {
    pub passage_id: String,
    pub citation: String,
}

/// Document-level choices live on the study root so GraphStore replays them
/// in the same transaction as their geometry. Measurements stay in StudyLayout.
#[derive(Debug, Clone, PartialEq)]
pub struct StudyPresentation {
    pub root: NodeId,
    pub mode: ActiveLayout,
    pub preset: &'static str,
    pub routes: BTreeMap<jellyflow::EdgeId, (EdgeRoute, Vec<CanvasPoint>)>,
}

/// Typed mindmap / excerpt card payload stored inside [`StudyStore`].
#[derive(Debug, Clone, PartialEq)]
pub struct StudyCard {
    pub title: String,
    pub excerpt: String,
    pub note: String,
    pub sources: Vec<ExcerptSource>,
    pub accent: AccentColor,
    pub tags: Vec<String>,
    pub is_frame: bool,
    pub presentation: Option<Box<StudyPresentation>>,
}

impl StudyCard {
    #[must_use]
    pub fn topic(title: impl Into<String>, note: impl Into<String>, accent: AccentColor) -> Self {
        Self {
            title: title.into(),
            excerpt: String::new(),
            note: note.into(),
            sources: Vec::new(),
            accent,
            tags: Vec::new(),
            presentation: None,
            is_frame: false,
        }
    }

    #[must_use]
    pub fn excerpt_card(
        title: impl Into<String>,
        excerpt: impl Into<String>,
        note: impl Into<String>,
        source_ref: impl Into<String>,
        passage_id: impl Into<String>,
        accent: AccentColor,
        tags: &[&str],
    ) -> Self {
        Self {
            title: title.into(),
            excerpt: excerpt.into(),
            note: note.into(),
            sources: vec![ExcerptSource {
                passage_id: passage_id.into(),
                citation: source_ref.into(),
            }],
            accent,
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            presentation: None,
            is_frame: false,
        }
    }

    #[must_use]
    pub fn frame(
        title: impl Into<String>,
        subtitle: impl Into<String>,
        accent: AccentColor,
    ) -> Self {
        Self {
            title: title.into(),
            excerpt: String::new(),
            note: subtitle.into(),
            sources: Vec::new(),
            accent,
            tags: Vec::new(),
            presentation: None,
            is_frame: true,
        }
    }

    /// Compact citation pill label showing the primary source and merged source count if > 1.
    #[must_use]
    pub fn citation_label(&self) -> Option<String> {
        let first = self.sources.first()?;
        if self.sources.len() == 1 {
            Some(first.citation.clone())
        } else {
            Some(format!("{} (+{})", first.citation, self.sources.len() - 1))
        }
    }

    /// Iterates every linked reader passage ID owned by this card (including merged excerpts).
    pub fn passage_ids(&self) -> impl Iterator<Item = &str> {
        self.sources.iter().map(|s| s.passage_id.as_str())
    }

    /// Merges another card's quotes, commentary, tags, and all source links into `self`.
    pub fn merge_source_card(&mut self, other: &StudyCard) {
        if !other.excerpt.is_empty() {
            if !self.excerpt.is_empty() {
                self.excerpt.push_str("\n— ");
            }
            if let Some(cit) = other.citation_label() {
                self.excerpt.push('[');
                self.excerpt.push_str(&cit);
                self.excerpt.push_str("] ");
            }
            self.excerpt.push_str(&other.excerpt);
        }
        if !other.title.is_empty() || !other.note.is_empty() {
            if !self.note.is_empty() {
                self.note.push_str(" · ");
            }
            self.note.push_str(&other.title);
            if !other.note.is_empty() {
                if !other.title.is_empty() {
                    self.note.push_str(": ");
                }
                self.note.push_str(&other.note);
            }
        }
        for source in &other.sources {
            if !self.sources.contains(source) {
                self.sources.push(source.clone());
            }
        }
        for tag in &other.tags {
            if !self.tags.iter().any(|t| t == tag) {
                self.tags.push(tag.clone());
            }
        }
    }
}

/// Source document passage shown in the left document reader pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderPassage {
    pub id: String,
    pub section: String,
    pub page_ref: String,
    pub title: String,
    pub quote: String,
    pub accent: AccentColor,
}

impl ReaderPassage {
    pub fn excerpt_node(&self, pos: CanvasPoint) -> Node<StudyCard> {
        Node::new(
            "study.card",
            pos,
            StudyCard::excerpt_card(
                &self.title,
                &self.quote,
                "",
                &self.page_ref,
                &self.id,
                self.accent,
                &["Excerpt"],
            ),
        )
        .with_sizing(NodeSizing::fixed_width(256.0))
    }
}

/// Structured citation provenance stored directly on an authored relation's edge payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EdgeAttachment {
    pub passage_ids: Vec<String>,
    pub source_card: Option<NodeId>,
    pub label_slot: Option<usize>,
    pub citation: String,
    pub title: String,
}

/// Typed payload for authored edges in the study canvas.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StudyEdgeData {
    /// Seed links describe the same chapters as the colored structural branches.
    pub chapter_link: bool,
    pub attachments: Vec<EdgeAttachment>,
}

/// Study workspace graph carrying typed cards and typed relation provenance.
pub type StudyGraph = Graph<StudyCard, StudyEdgeData, ()>;

/// Both directions are rebuilt together at the document notification boundary, including undo.
#[derive(Default)]
pub struct Occurrences<K> {
    pub cards: BTreeMap<K, BTreeSet<NodeId>>,
    pub passages: BTreeMap<NodeId, BTreeSet<K>>,
    pub edges: BTreeMap<K, BTreeSet<EdgeId>>,
    pub edge_passages: BTreeMap<EdgeId, BTreeSet<K>>,
}

impl<K: Ord> Occurrences<K> {
    #[must_use]
    pub fn count_for_passage(&self, key: &K) -> usize {
        self.cards.get(key).map_or(0, BTreeSet::len) + self.edges.get(key).map_or(0, BTreeSet::len)
    }
}

/// Action offered by the reader for a passage's current canvas placements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcerptView {
    Unlinked,
    Card(NodeId),
    Link(EdgeId),
    Placements(usize),
}

impl ExcerptView {
    pub fn button_label(self) -> Option<String> {
        match self {
            Self::Unlinked => None,
            Self::Card(_) | Self::Link(_) => Some("View".into()),
            Self::Placements(count) => Some(format!("View · {count}")),
        }
    }
}

impl Occurrences<usize> {
    pub fn excerpt_view(&self, ix: usize) -> ExcerptView {
        match self.count_for_passage(&ix) {
            0 => ExcerptView::Unlinked,
            1 => self
                .cards
                .get(&ix)
                .and_then(BTreeSet::first)
                .copied()
                .map(ExcerptView::Card)
                .or_else(|| {
                    self.edges
                        .get(&ix)
                        .and_then(BTreeSet::first)
                        .copied()
                        .map(ExcerptView::Link)
                })
                .unwrap_or(ExcerptView::Unlinked),
            count => ExcerptView::Placements(count),
        }
    }

    pub fn index(graph: &StudyGraph, passages: &[ReaderPassage]) -> Self {
        let ids: BTreeMap<_, _> = passages
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.as_str(), i))
            .collect();
        let mut index = Self::default();
        for (&id, node) in &graph.nodes {
            for &ix in node.data.passage_ids().filter_map(|key| ids.get(key)) {
                index.cards.entry(ix).or_default().insert(id);
                index.passages.entry(id).or_default().insert(ix);
            }
        }
        for (&edge_id, edge) in &graph.edges {
            for attachment in &edge.data.attachments {
                for &ix in attachment
                    .passage_ids
                    .iter()
                    .filter_map(|key| ids.get(key.as_str()))
                {
                    index.edges.entry(ix).or_default().insert(edge_id);
                    index.edge_passages.entry(edge_id).or_default().insert(ix);
                }
            }
        }
        index
    }
}

/// The drag owns the uncommitted card. Neither preview nor drop allocates another ID.
pub struct PendingExcerpt {
    pub node: Node<StudyCard>,
    pub spec: jellyflow_mindmap::PendingNodeSpec,
}

impl PendingExcerpt {
    pub fn new(
        passage: &ReaderPassage,
        measure: impl FnOnce(&Node<StudyCard>) -> CanvasSize,
    ) -> Self {
        let mut node = passage.excerpt_node(CanvasPoint::default());
        node.data.note = "Excerpted via cross-pane drag".into();
        let mut spec = jellyflow_mindmap::PendingNodeSpec::new(node.id, measure(&node));
        spec.sizing = node.sizing;
        Self { node, spec }
    }

    pub fn into_merge_data(self) -> StudyCard {
        let mut data = self.node.data;
        // The creation note belongs only to the premeasured standalone card.
        data.note.clear();
        data
    }
}

/// Initial IDs kept by the showcase for demo shortcuts (fold, focus, root).
pub struct StudyWorkspaceSeed {
    pub store: StudyStore,
    pub passages: Vec<ReaderPassage>,
    pub root_id: NodeId,
    #[cfg(test)]
    pub layout_chapter_id: NodeId,
    pub focus_demo_id: NodeId,
}

/// Builds the study paper passages and pre-laid-out bilateral mindmap + synthesis frame.
#[must_use]
pub fn build_initial_study_workspace() -> StudyWorkspaceSeed {
    let passages = vec![
        ReaderPassage {
            id: "p1".into(),
            section: "1. Tri-Axis Graph Semantics".into(),
            page_ref: "p. 2 · §1".into(),
            title: "Orthogonal Topology Axes".into(),
            quote: "Separating ordered branch hierarchy, spatial container membership, and conceptual reference links lets mindmap layouts reflow cleanly without cross-links introducing cycles.".into(),
            accent: AccentColor::Indigo,
        },
        ReaderPassage {
            id: "p2".into(),
            section: "2. Bidirectional Excerpt Workflow".into(),
            page_ref: "p. 4 · §2".into(),
            title: "Drag-Out Drop Arbitration".into(),
            quote: "Dragging an excerpt across a split pane activates geometric zones: edge bands insert siblings, outer flanks attach children, Alt at a card center merges, and frames enclose synthesis cards.".into(),
            accent: AccentColor::Teal,
        },
        ReaderPassage {
            id: "p3".into(),
            section: "2. Bidirectional Excerpt Workflow".into(),
            page_ref: "p. 5 · §1".into(),
            title: "Card Merge & Synthesis".into(),
            quote: "Holding Alt while dropping one excerpt onto another combines quotes and commentary into a single undo step while preserving source citations.".into(),
            accent: AccentColor::Amber,
        },
        ReaderPassage {
            id: "p4".into(),
            section: "3. Linear-Time Variable-Height Layout".into(),
            page_ref: "p. 8 · §3".into(),
            title: "Non-Layered FlexTree Contours".into(),
            quote: "Unlike uniform-stride trees that waste whitespace around 36px keywords next to 360px excerpts, contour-threaded FlexTree packs variable-height cards tightly in O(N) time.".into(),
            accent: AccentColor::Emerald,
        },
        ReaderPassage {
            id: "p5".into(),
            section: "3. Linear-Time Variable-Height Layout".into(),
            page_ref: "p. 9 · §2".into(),
            title: "Same-Frame Two-Phase Measurement".into(),
            quote: "Flushing wrapped card heights during prepaint lets the edge canvas read post-layout rectangles on the exact same frame, eliminating 1-frame connector lag.".into(),
            accent: AccentColor::Violet,
        },
        ReaderPassage {
            id: "p6".into(),
            section: "4. Folding, Hoisting & Cross-Links".into(),
            page_ref: "p. 12 · §1".into(),
            title: "Proxied Collapse Edges".into(),
            quote: "When a study branch collapses, cross-links targeting hidden descendants reroute cleanly onto the collapsed ancestor badge so conceptual connections never vanish silently.".into(),
            accent: AccentColor::Rose,
        },
        ReaderPassage {
            id: "p7".into(),
            section: "5. Obstacle-Avoiding Orthogonal Routing".into(),
            page_ref: "p. 15 · §2".into(),
            title: "Shoal Orthogonal Cross-Link Routing".into(),
            quote: "Long-range reference links can run through Shoal's visibility-graph orthogonal router to detour cleanly around intermediate excerpt cards.".into(),
            accent: AccentColor::Violet,
        },
        ReaderPassage {
            id: "p8".into(),
            section: "5. Obstacle-Avoiding Orthogonal Routing".into(),
            page_ref: "p. 16 · §1".into(),
            title: "3-Tier Semantic Zoom LOD".into(),
            quote: "Full cards show quotes and tags; Compact mode condenses to crisp headers; Overview renders bold semantic blocks while locking canonical measurements untouched.".into(),
            accent: AccentColor::Teal,
        },
    ];

    let mut graph: StudyGraph = StudyGraph::new();
    let mut initial_sizes: BTreeMap<NodeId, CanvasSize> = BTreeMap::new();

    // Match the chapter card width so the central capsule fits on a single line.
    const ROOT_WIDTH: f32 = 272.;
    let mut root_node = Node::new(
        "study.card",
        CanvasPoint::default(),
        StudyCard::topic("Spatial Note Engines", "", AccentColor::Indigo),
    )
    .with_sizing(NodeSizing::fixed_width(ROOT_WIDTH));
    let root_id = root_node.id;
    root_node.data.presentation = Some(Box::new(StudyPresentation {
        root: root_id,
        mode: ActiveLayout::default(),
        preset: StudyPreset::study_cards().slug,
        routes: BTreeMap::new(),
    }));
    graph.add_node(root_node);
    initial_sizes.insert(root_id, CanvasSize::new(ROOT_WIDTH, 52.0));

    let add_cluster = |graph: &mut StudyGraph,
                       sizes: &mut BTreeMap<NodeId, CanvasSize>,
                       title: &str,
                       accent: AccentColor,
                       side: BranchSide,
                       order: i64|
     -> NodeId {
        let mut frame = Node::new(
            "study.frame",
            CanvasPoint::default(),
            StudyCard::frame(title, "", accent),
        )
        .with_sizing(NodeSizing::fixed(300.0, 220.0));
        frame.is_container = true;
        frame.z_index = -10;
        frame.branch_parent = Some(root_id);
        frame.branch_side = side;
        frame.sibling_order = order;
        let id = graph.add_node(frame);
        sizes.insert(id, CanvasSize::new(300.0, 220.0));
        id
    };

    let add_member = |graph: &mut StudyGraph,
                      sizes: &mut BTreeMap<NodeId, CanvasSize>,
                      cluster: NodeId,
                      order: i64,
                      est_height: f32,
                      card: StudyCard|
     -> NodeId {
        let mut node = Node::new("study.card", CanvasPoint::default(), card)
            .with_sizing(NodeSizing::fixed_width(272.0));
        node.container = Some(cluster);
        node.expand_container = true;
        node.sibling_order = order;
        let id = graph.add_node(node);
        sizes.insert(id, CanvasSize::new(272.0, est_height));
        id
    };

    // Cluster I (Top-Left): Soft Periwinkle Blue
    let cluster_topology = add_cluster(
        &mut graph,
        &mut initial_sizes,
        "I. TOPOLOGY & ARCHITECTURE",
        AccentColor::Indigo,
        BranchSide::Left,
        10,
    );
    let card_ortho = add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_topology,
        10,
        92.0,
        StudyCard::excerpt_card(
            "Orthogonal Topology Axes",
            "• Separating ordered branch hierarchy\n• Spatial container membership\n• Conceptual reference links",
            "",
            "p. 2",
            "p1",
            AccentColor::Indigo,
            &["Architecture"],
        ),
    );
    add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_topology,
        20,
        54.0,
        StudyCard::excerpt_card(
            "Tri-Axis Topology",
            "",
            "",
            "p. 2",
            "p1",
            AccentColor::Indigo,
            &["Topology"],
        ),
    );
    add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_topology,
        30,
        54.0,
        StudyCard::excerpt_card(
            "Reading & Excerpt Pipeline",
            "",
            "",
            "p. 4",
            "p2",
            AccentColor::Indigo,
            &["Workflow"],
        ),
    );

    // Cluster III (Bottom-Left): Soft Seafoam Teal
    let cluster_layout = add_cluster(
        &mut graph,
        &mut initial_sizes,
        "III. LAYOUT ENGINE",
        AccentColor::Teal,
        BranchSide::Left,
        30,
    );
    let card_flextree = add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_layout,
        10,
        78.0,
        StudyCard::excerpt_card(
            "Non-Layered FlexTree Contours",
            "• Eliminates uniform-stride whitespace\n• Packs variable-height cards in O(N)",
            "",
            "p. 8",
            "p4",
            AccentColor::Teal,
            &["Performance"],
        ),
    );
    add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_layout,
        20,
        68.0,
        StudyCard::excerpt_card(
            "Same-Frame Measurement",
            "• Flushes wrapped card heights in prepaint",
            "",
            "p. 9",
            "p5",
            AccentColor::Teal,
            &["Zero-Lag"],
        ),
    );
    add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_layout,
        30,
        44.0,
        StudyCard::excerpt_card(
            "Subtree Focus Hoist",
            "",
            "",
            "p. 6",
            "p6",
            AccentColor::Teal,
            &[],
        ),
    );

    // Cluster II (Top-Right): Soft Warm Coral
    let cluster_workflow = add_cluster(
        &mut graph,
        &mut initial_sizes,
        "II. WORKFLOW & ARBITRATION",
        AccentColor::Rose,
        BranchSide::Right,
        20,
    );
    let card_drop = add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_workflow,
        10,
        92.0,
        StudyCard::excerpt_card(
            "Drag-Out Drop Arbitration",
            "• Activates geometric zones across panes\n• Edge bands insert siblings\n• Alt-drag merges cards",
            "",
            "p. 4",
            "p2",
            AccentColor::Rose,
            &["Interaction"],
        ),
    );
    add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_workflow,
        20,
        92.0,
        StudyCard::excerpt_card(
            "Card Merge & Synthesis",
            "• Combines quotes & commentary\n• Single undo step\n• Preserves source citations",
            "",
            "p. 5",
            "p3",
            AccentColor::Rose,
            &["Synthesis"],
        ),
    );
    add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_workflow,
        30,
        44.0,
        StudyCard::excerpt_card(
            "Bidirectional Excerpt Flow",
            "",
            "",
            "p. 4",
            "p2",
            AccentColor::Rose,
            &[],
        ),
    );

    // Cluster IV (Bottom-Right): Soft Cool Slate
    let cluster_synthesis = add_cluster(
        &mut graph,
        &mut initial_sizes,
        "IV. SYNTHESIS & GRAPH",
        AccentColor::Violet,
        BranchSide::Right,
        40,
    );
    let card_core = add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_synthesis,
        10,
        92.0,
        StudyCard::excerpt_card(
            "Core Synthesis",
            "• Zero-lag prepaint + O(N) FlexTree\n• Combines quotes & commentary\n• Preserves source citations",
            "",
            "",
            "p3",
            AccentColor::Violet,
            &["Core"],
        ),
    );
    let card_crosslink = add_member(
        &mut graph,
        &mut initial_sizes,
        cluster_synthesis,
        20,
        54.0,
        StudyCard::excerpt_card(
            "Cross-Link Graph",
            "",
            "",
            "p. 12",
            "p6",
            AccentColor::Violet,
            &["Graph"],
        ),
    );

    // Sweeping organic conceptual links from central hub to the 4 spatial clusters.
    for (src, dst, label, src_anchor, dst_anchor, curvature) in [
        (
            root_id,
            card_ortho,
            "synthesizes",
            EdgeAnchor::side(jellyflow::HandlePosition::Left),
            EdgeAnchor::side(jellyflow::HandlePosition::Right),
            0.44_f32,
        ),
        (
            root_id,
            card_drop,
            "triggers",
            EdgeAnchor::side(jellyflow::HandlePosition::Right),
            EdgeAnchor::side(jellyflow::HandlePosition::Left),
            0.44_f32,
        ),
        (
            root_id,
            card_flextree,
            "powers",
            EdgeAnchor::side(jellyflow::HandlePosition::Left),
            EdgeAnchor::side(jellyflow::HandlePosition::Right),
            0.44_f32,
        ),
        (
            root_id,
            card_core,
            "extends",
            EdgeAnchor::side(jellyflow::HandlePosition::Right),
            EdgeAnchor::side(jellyflow::HandlePosition::Left),
            0.44_f32,
        ),
        (
            root_id,
            card_crosslink,
            "cross-links",
            EdgeAnchor::side(jellyflow::HandlePosition::Bottom),
            EdgeAnchor::side(jellyflow::HandlePosition::Left),
            0.38_f32,
        ),
    ] {
        let mut edge = Edge::<StudyEdgeData>::between_nodes(src, dst);
        edge.kind = EdgeKind::Reference;
        edge.route = EdgeRoute::bezier_with_curvature(curvature);
        edge.source_anchor = src_anchor;
        edge.target_anchor = dst_anchor;
        edge.target_marker = EdgeMarkerKind::None;
        edge.data.chapter_link = true;
        edge.label = Some(label.to_owned());
        graph.add_edge(edge);
    }

    let mut initial_layout = StudyLayout::new(root_id);
    initial_layout.sizes.clone_from(&initial_sizes);
    match initial_layout.layout_changes(&graph, Some(root_id), None) {
        Ok(changes) => apply_geometry_changes(&mut graph, changes),
        Err(error) => eprintln!("Could not lay out the initial study workspace: {error}"),
    }

    StudyWorkspaceSeed {
        store: StudyStore::new(graph),
        passages,
        root_id,
        #[cfg(test)]
        layout_chapter_id: cluster_layout,
        focus_demo_id: cluster_workflow,
    }
}
