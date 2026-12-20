//! Domain data model and pre-populated reading + spatial mindmap study workspace.

mod layout;
#[path = "study_shared.rs"]
pub mod shared;
mod store;
mod theme;

use std::collections::BTreeMap;

use gpui_kit::{Hsla, hsla};
use jellyflow::{
    BranchAttachment, BranchConnectorStyle, BranchSide, BranchSummary, CanvasPoint, CanvasProfile,
    CanvasSize, DropMergeMode, Edge, EdgeAnchor, EdgeKind, EdgeMarkerKind, EdgeRoute, Graph, Node,
    NodeId, NodeSizing,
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
        profile.bindings.context_menu = true;
        profile.connection.default_port_edge_kind = EdgeKind::Reference;
        profile.scene.structural_connectors = theme.structural_connector_mode();
        profile.drop.orientation = theme.skeleton.default_layout;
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
            (Self::Indigo, false) => hsla(0.64, 0.72, 0.52, 1.0),
            (Self::Indigo, true) => hsla(0.64, 0.80, 0.66, 1.0),
            (Self::Teal, false) => hsla(0.50, 0.70, 0.40, 1.0),
            (Self::Teal, true) => hsla(0.50, 0.72, 0.56, 1.0),
            (Self::Amber, false) => hsla(0.10, 0.86, 0.48, 1.0),
            (Self::Amber, true) => hsla(0.10, 0.88, 0.60, 1.0),
            (Self::Rose, false) => hsla(0.96, 0.76, 0.54, 1.0),
            (Self::Rose, true) => hsla(0.96, 0.82, 0.66, 1.0),
            (Self::Violet, false) => hsla(0.75, 0.66, 0.54, 1.0),
            (Self::Violet, true) => hsla(0.75, 0.78, 0.68, 1.0),
            (Self::Emerald, false) => hsla(0.41, 0.68, 0.40, 1.0),
            (Self::Emerald, true) => hsla(0.41, 0.74, 0.54, 1.0),
        }
    }

    #[must_use]
    pub fn tint(self, dark: bool) -> Hsla {
        let base = self.stripe(dark);
        Hsla {
            a: if dark { 0.16 } else { 0.10 },
            ..base
        }
    }

    #[must_use]
    pub fn pill_bg(self, dark: bool) -> Hsla {
        let base = self.stripe(dark);
        Hsla {
            a: if dark { 0.24 } else { 0.14 },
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

/// Initial IDs kept by the showcase for demo shortcuts (fold, focus, root).
pub struct StudyWorkspaceSeed {
    pub store: StudyStore,
    pub passages: Vec<ReaderPassage>,
    pub root_id: NodeId,
    pub foldable_branch_id: NodeId,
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

    let mut graph: Graph<StudyCard, (), ()> = Graph::new();
    let mut initial_sizes: BTreeMap<NodeId, CanvasSize> = BTreeMap::new();

    let add_card = |graph: &mut Graph<StudyCard, (), ()>,
                    sizes: &mut BTreeMap<NodeId, CanvasSize>,
                    card: StudyCard,
                    width: f32,
                    est_height: f32,
                    parent: Option<NodeId>,
                    order: i64,
                    side: BranchSide|
     -> NodeId {
        let mut node = Node::new("study.card", CanvasPoint::default(), card)
            .with_sizing(NodeSizing::fixed_width(width));
        node.branch_parent = parent;
        node.sibling_order = order;
        node.branch_side = side;
        let id = graph.add_node(node);
        sizes.insert(id, CanvasSize::new(width, est_height));
        id
    };

    // Root node
    let root_id = add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::topic(
            "Spatial Note Engines",
            "Tri-axis mindmap + reading canvas powered by Jellyflow & gpui-kit",
            AccentColor::Indigo,
        ),
        250.0,
        104.0,
        None,
        0,
        BranchSide::Auto,
    );

    // Left Wing: Reading & Excerpt Pipeline
    let left_hub = add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::topic(
            "Reading & Excerpt Pipeline",
            "Split-pane PDF drag-out, drop arbitration & bidirectional jumps",
            AccentColor::Teal,
        ),
        228.0,
        88.0,
        Some(root_id),
        10,
        BranchSide::Left,
    );

    add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::excerpt_card(
            "Drag-Out Drop Arbitration",
            "Dragging an excerpt across a split pane activates geometric zones: edge bands insert siblings, outer flanks attach children, and Alt at a card center merges.",
            "Try dragging any passage from the Left Reader onto a card edge or gap!",
            "p. 4 · §2",
            "p2",
            AccentColor::Teal,
            &["DnD", "DropZones"],
        ),
        264.0,
        178.0,
        Some(left_hub),
        10,
        BranchSide::Left,
    );

    add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::excerpt_card(
            "Tri-Axis Topology",
            "Ordered branches, spatial frames & reference cross-links stay orthogonal.",
            "",
            "p. 2 · §1",
            "p1",
            AccentColor::Indigo,
            &["ADR-0001"],
        ),
        232.0,
        108.0,
        Some(left_hub),
        20,
        BranchSide::Left,
    );

    let left_c3 = add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::excerpt_card(
            "Card Merge & Synthesis",
            "Alt-dropping one excerpt onto another combines quotes and commentary in one undo step.",
            "Preserves source page links cleanly.",
            "p. 5 · §1",
            "p3",
            AccentColor::Amber,
            &["Merge", "Undo"],
        ),
        252.0,
        152.0,
        Some(left_hub),
        30,
        BranchSide::Left,
    );

    // Keep the summary on the lower branch so folding it compacts the right wing.
    let right_layout_hub = add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::topic(
            "FlexTree & Semantic LOD",
            "O(N) contour packing + zero-lag two-phase measurement",
            AccentColor::Emerald,
        ),
        234.0,
        88.0,
        Some(root_id),
        30,
        BranchSide::Right,
    );

    let right_l1 = add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::excerpt_card(
            "Non-Layered FlexTree",
            "Contour-threaded packing keeps compact keyword pills tight beside tall 360px excerpts in linear O(N) time.",
            "Anchor-stable reflow keeps edited cards pinned in place.",
            "p. 8 · §3",
            "p4",
            AccentColor::Emerald,
            &["O(N)", "FlexTree"],
        ),
        266.0,
        166.0,
        Some(right_layout_hub),
        10,
        BranchSide::Right,
    );

    let right_l2 = add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::excerpt_card(
            "Same-Frame Measurement",
            "Flushing wrapped heights in prepaint feeds exact card bounds to the edge canvas on the very same frame.",
            "",
            "p. 9 · §2",
            "p5",
            AccentColor::Violet,
            &["Two-Phase", "0-Lag"],
        ),
        252.0,
        134.0,
        Some(right_layout_hub),
        20,
        BranchSide::Right,
    );

    // Upper right branch: Fold, Hoist & Cross-Links
    let cross_link_hub = add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::topic(
            "Fold, Hoist & Cross-Links",
            "Use Fold or press F to collapse this branch. Double-click to edit.",
            AccentColor::Rose,
        ),
        236.0,
        92.0,
        Some(root_id),
        20,
        BranchSide::Right,
    );

    let fold_c1 = add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::excerpt_card(
            "Proxied Collapse Edges",
            "Cross-links targeting hidden descendants reroute onto the collapsed ancestor badge with dotted indicators.",
            "Fold the parent branch to watch the violet link reroute live!",
            "p. 12 · §1",
            "p6",
            AccentColor::Rose,
            &["Fold", "Proxy"],
        ),
        260.0,
        162.0,
        Some(cross_link_hub),
        20,
        BranchSide::Right,
    );

    add_card(
        &mut graph,
        &mut initial_sizes,
        StudyCard::topic(
            "Subtree Focus Hoist",
            "Isolate one branch into a clean focus view without mutating document state.",
            AccentColor::Rose,
        ),
        236.0,
        94.0,
        Some(cross_link_hub),
        10,
        BranchSide::Right,
    );

    let summary = Node::new(
        "study.card",
        CanvasPoint::default(),
        StudyCard::topic(
            "Zero-Lag Layout",
            "Measure each card, then route its links in the same frame.",
            AccentColor::Emerald,
        ),
    )
    .with_sizing(NodeSizing::fixed_width(196.0))
    // Face the target range even when Radial Bloom places the card above it.
    .with_branch_connector(
        BranchConnectorStyle::new().with_attachment(BranchAttachment::SideCenter),
    )
    .with_branch_summary(BranchSummary::new(right_layout_hub, [right_l1, right_l2]));
    initial_sizes.insert(graph.add_node(summary), CanvasSize::new(196.0, 112.0));

    // Run initial Bilateral FlexTree layout on the mindmap nodes before placing synthesis frame.
    let mut initial_layout = StudyLayout::new(root_id);
    initial_layout.sizes.clone_from(&initial_sizes);
    let changes = initial_layout
        .layout_changes(&graph, Some(root_id), None)
        .expect("valid initial study tree");
    apply_geometry_changes(&mut graph, changes);

    // Add a thematic Container Frame below the mindmap holding 2 synthesis cards.
    let map_bounds = graph
        .nodes
        .iter()
        .fold(None::<(f32, f32, f32, f32)>, |acc, (id, n)| {
            let s = initial_sizes
                .get(id)
                .copied()
                .unwrap_or(CanvasSize::new(240.0, 120.0));
            let (l, t, r, b) = (n.pos.x, n.pos.y, n.pos.x + s.width, n.pos.y + s.height);
            Some(match acc {
                None => (l, t, r, b),
                Some((al, at, ar, ab)) => (al.min(l), at.min(t), ar.max(r), ab.max(b)),
            })
        })
        .unwrap_or((0.0, 0.0, 900.0, 500.0));
    let frame_center_x = (map_bounds.0 + map_bounds.2) * 0.5;
    let frame_top = map_bounds.3 + 64.0;

    let mut frame_node = Node::new(
        "study.frame",
        CanvasPoint::new(frame_center_x - 300.0, frame_top),
        StudyCard::frame(
            "Synthesis Frame",
            "Drag cards in or out",
            AccentColor::Violet,
        ),
    )
    .with_sizing(NodeSizing::fixed(600.0, 196.0));
    frame_node.is_container = true;
    frame_node.z_index = -10;
    frame_node.sibling_order = 90;
    let frame_id = graph.add_node(frame_node);
    initial_sizes.insert(frame_id, CanvasSize::new(600.0, 196.0));

    let mut syn_a = Node::new(
        "study.card",
        CanvasPoint::new(frame_center_x - 274.0, frame_top + 60.0),
        StudyCard::topic(
            "Core Synthesis",
            "Zero-lag prepaint + O(N) FlexTree lets 5k-card study maps edit at 120 FPS.",
            AccentColor::Violet,
        ),
    )
    .with_sizing(NodeSizing::fixed_width(256.0));
    syn_a.container = Some(frame_id);
    syn_a.expand_container = true;
    syn_a.sibling_order = 100;
    let syn_a_id = graph.add_node(syn_a);
    initial_sizes.insert(syn_a_id, CanvasSize::new(256.0, 102.0));

    let mut syn_b = Node::new(
        "study.card",
        CanvasPoint::new(frame_center_x + 18.0, frame_top + 60.0),
        StudyCard::topic(
            "Cross-Link Graph",
            "Dashed violet Reference edges connect ideas across branches without breaking tree layout.",
            AccentColor::Amber,
        ),
    )
    .with_sizing(NodeSizing::fixed_width(256.0));
    syn_b.container = Some(frame_id);
    syn_b.expand_container = true;
    syn_b.sibling_order = 110;
    let syn_b_id = graph.add_node(syn_b);
    initial_sizes.insert(syn_b_id, CanvasSize::new(256.0, 102.0));

    // Conceptual dashed Reference cross-links (NEVER distort FlexTree, zero title/card piercing!).
    for (src, dst, label, src_anchor, dst_anchor, curvature) in [
        (
            left_c3,
            syn_a_id,
            "synthesizes",
            EdgeAnchor::side(jellyflow::HandlePosition::Right),
            EdgeAnchor::side(jellyflow::HandlePosition::Left),
            0.38_f32,
        ),
        (
            fold_c1,
            syn_a_id,
            "proxies on fold",
            EdgeAnchor::side(jellyflow::HandlePosition::Left),
            EdgeAnchor::side(jellyflow::HandlePosition::Top),
            0.34_f32,
        ),
        (
            right_l2,
            syn_b_id,
            "powers",
            EdgeAnchor::side(jellyflow::HandlePosition::Bottom),
            EdgeAnchor::side(jellyflow::HandlePosition::Right),
            0.42_f32,
        ),
    ] {
        let mut edge = Edge::between_nodes(src, dst);
        edge.kind = EdgeKind::Reference;
        edge.route = EdgeRoute::Bezier { curvature };
        edge.source_anchor = src_anchor;
        edge.target_anchor = dst_anchor;
        edge.target_marker = EdgeMarkerKind::ArrowClosed;
        edge.label = Some(label.to_owned());
        graph.add_edge(edge);
    }

    initial_layout.sizes = initial_sizes;
    let fits = initial_layout.fit_changes(&graph, None);
    apply_geometry_changes(&mut graph, fits);

    StudyWorkspaceSeed {
        store: StudyStore::new(graph),
        passages,
        root_id,
        foldable_branch_id: right_layout_hub,
        focus_demo_id: cross_link_hub,
    }
}
