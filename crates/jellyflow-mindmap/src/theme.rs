//! Serializable mindmap styles. Colors use straight alpha and sRGB byte channels.
use crate::{MindmapLayout, MindmapRadialOptions};
use jellyflow::{
    BranchAttachment, BranchConnectorStyle, BranchLayoutMode, CanvasEngine, CanvasProfile,
    CanvasView, DocumentKey, EdgeRoute, FloatingStrategy, GraphSource, NodeFacts, NodeId,
    StrokeCap, StructuralConnectorMode, SummaryBracketShape, ViewPoint, ViewRect,
};
use jellyflow::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

pub type ThemeColor = jellyflow::Rgba8;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum NodeShape {
    RoundedRect { radius_px: f32 },
    Pill,
    Underline,
    Borderless,
    Card,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ThemeGridKind {
    None,
    Dots,
    Lines,
    Cross,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CanvasSurfaceStyle {
    pub background: ThemeColor,
    pub grid_kind: ThemeGridKind,
    pub grid_color: ThemeColor,
    pub dark: bool,
}

impl CanvasSurfaceStyle {
    pub const fn new(background: ThemeColor, dark: bool) -> Self {
        Self {
            background,
            grid_kind: ThemeGridKind::None,
            grid_color: background,
            dark,
        }
    }
    #[must_use]
    pub const fn with_grid(mut self, kind: ThemeGridKind, color: ThemeColor) -> Self {
        self.grid_kind = kind;
        self.grid_color = color;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum BranchColorMode {
    RainbowByRootBranch,
    Monochrome,
    ByDepth,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BranchStrokeStyle {
    pub route: EdgeRoute,
    pub attachment: BranchAttachment,
    pub root_width_px: f32,
    pub min_width_px: f32,
    /// Multiplier per level after the first.
    pub depth_decay: f32,
    /// End width as a fraction of start width, subject to the minimum.
    pub taper_ratio: f32,
    pub color_mode: BranchColorMode,
}

impl BranchStrokeStyle {
    pub const fn new(route: EdgeRoute, attachment: BranchAttachment) -> Self {
        Self {
            route,
            attachment,
            root_width_px: 3.,
            min_width_px: 1.5,
            depth_decay: 0.8,
            taper_ratio: 1.,
            color_mode: BranchColorMode::RainbowByRootBranch,
        }
    }
    #[must_use]
    pub const fn with_widths(mut self, root: f32, min: f32, decay: f32, taper: f32) -> Self {
        self.root_width_px = root;
        self.min_width_px = min;
        self.depth_decay = decay;
        self.taper_ratio = taper;
        self
    }
    #[must_use]
    pub const fn with_color_mode(mut self, mode: BranchColorMode) -> Self {
        self.color_mode = mode;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LevelNodeStyle {
    pub shape: NodeShape,
    pub font_size_px: f32,
    pub font_weight: u16,
    pub padding_x_px: f32,
    pub padding_y_px: f32,
    pub border_width_px: f32,
    pub fill: Option<ThemeColor>,
    pub border: Option<ThemeColor>,
    pub text: Option<ThemeColor>,
    /// Amount of branch color mixed into the card surface.
    pub fill_tint_alpha: u8,
}

impl LevelNodeStyle {
    pub const fn new(shape: NodeShape, font_size_px: f32, font_weight: u16) -> Self {
        Self {
            shape,
            font_size_px,
            font_weight,
            padding_x_px: 12.,
            padding_y_px: 7.,
            border_width_px: 1.,
            fill: None,
            border: None,
            text: None,
            fill_tint_alpha: 0,
        }
    }
    #[must_use]
    pub const fn with_padding(mut self, x: f32, y: f32) -> Self {
        self.padding_x_px = x;
        self.padding_y_px = y;
        self
    }
    #[must_use]
    pub const fn with_tint(mut self, alpha: u8) -> Self {
        self.fill_tint_alpha = alpha;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MindmapSkeleton {
    pub name: String,
    pub layout: MindmapLayout,
    pub branch: BranchStrokeStyle,
    /// Root first. The last entry also styles all deeper descendants.
    pub levels: Vec<LevelNodeStyle>,
    pub reference_route: EdgeRoute,
    pub reference_dashed: bool,
    #[serde(default)]
    pub summary_bracket_shape: SummaryBracketShape,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ColorPalette {
    pub name: String,
    pub surface: CanvasSurfaceStyle,
    pub root_fill: ThemeColor,
    pub root_text: ThemeColor,
    pub root_border: ThemeColor,
    pub branch_colors: Vec<ThemeColor>,
    pub neutral_trunk: ThemeColor,
    pub text_primary: ThemeColor,
    pub text_secondary: ThemeColor,
    pub card_surface: ThemeColor,
    pub card_border: ThemeColor,
    pub reference_edge: ThemeColor,
    pub accent: ThemeColor,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MindmapTheme {
    pub skeleton: MindmapSkeleton,
    pub palette: ColorPalette,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ResolvedEdgeTheme {
    pub start_color: ThemeColor,
    #[serde(default, alias = "end_color")]
    pub target_color: Option<ThemeColor>,
    pub start_width_px: f32,
    pub end_width_px: f32,
    pub is_tapered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ResolvedNodeTheme {
    pub shape: NodeShape,
    pub fill: ThemeColor,
    pub border: ThemeColor,
    pub text: ThemeColor,
    pub accent: ThemeColor,
    pub font_size_px: f32,
    pub font_weight: u16,
    pub padding_x_px: f32,
    pub padding_y_px: f32,
    pub border_width_px: f32,
    pub radius_px: f32,
    pub underlined: bool,
    /// Stroke width (in logical px) for an underlined topic when active layout
    /// supports underlines (`None` when `underlined` is `false`).
    #[serde(default)]
    pub underline_width_px: Option<f32>,
}

/// Screen-space stroke for an underlined node without a structural underline.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ResolvedUnderline {
    pub start: ViewPoint,
    pub end: ViewPoint,
    pub width_px: f32,
    pub color: ThemeColor,
    pub cap: StrokeCap,
}

impl ResolvedNodeTheme {
    /// Returns the underline stroke width the node renderer should paint when
    /// no derived structural connector already supplies its underline (for
    /// example on a summary topic in an underlined theme).
    #[must_use]
    pub const fn fallback_underline_width_px(self, has_structural_underline: bool) -> Option<f32> {
        if self.underlined && !has_structural_underline {
            self.underline_width_px
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ResolvedSummaryTheme {
    pub stroke_color: ThemeColor,
    pub stroke_width_px: f32,
    pub node: ResolvedNodeTheme,
}

#[derive(Default, Clone, Copy, Debug)]
struct BranchOverrides {
    layout: Option<BranchLayoutMode>,
    attachment: Option<BranchAttachment>,
}

/// First-level palette positions and inherited styles for one document loading.
#[derive(Default, Clone, Debug)]
pub struct BranchPaletteCache {
    key: Option<(DocumentKey, u64)>,
    indices: FxHashMap<NodeId, usize>,
    overrides_key: Option<(DocumentKey, (u64, u64))>,
    overrides: FxHashMap<NodeId, BranchOverrides>,
    path: Vec<(NodeId, BranchOverrides)>,
}

impl BranchPaletteCache {
    // An attachment edit can change geometry without changing topology. Cache
    // only authored overrides so themes and active layouts can share this lookup.
    fn inherited<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mut parent: Option<NodeId>,
        mut depth: u16,
    ) -> Option<BranchOverrides> {
        let key = (source.document_key(), source.revisions()?.spatial_key());
        if self.overrides_key != Some(key) {
            self.overrides.clear();
            self.overrides_key = Some(key);
        }
        let mut inherited = BranchOverrides::default();
        self.path.clear();
        while let Some(id) = parent {
            // A missing parent, cycle or saturated depth needs the guarded source walk.
            depth = depth.checked_sub(1)?;
            if let Some(&cached) = self.overrides.get(&id) {
                inherited = cached;
                break;
            }
            let node = source.node(id)?;
            self.path.push((
                id,
                BranchOverrides {
                    layout: crate::policy::tree_override(node.branch_layout),
                    attachment: node.branch_connector.and_then(|style| style.attachment),
                },
            ));
            parent = node.hierarchy_parent();
        }
        for (id, local) in self.path.drain(..).rev() {
            inherited.layout = local.layout.or(inherited.layout);
            inherited.attachment = local.attachment.or(inherited.attachment);
            self.overrides.insert(id, inherited);
        }
        Some(inherited)
    }

    /// Unversioned projections bypass the cache without displacing the committed document.
    pub fn index<S: GraphSource + ?Sized>(&mut self, source: &S, branch: NodeId) -> Option<usize> {
        let Some(revisions) = source.revisions() else {
            return document_root_branch_index(source, branch);
        };
        let key = (source.document_key(), revisions.topology);
        if self.key != Some(key) {
            self.indices = document_root_branch_indices(source);
            self.key = Some(key);
        }
        self.indices.get(&branch).copied()
    }
}

/// Discard theme-dependent measurements and motion while preserving document-local view state.
pub fn reset_theme<S: GraphSource + ?Sized>(
    engine: &mut CanvasEngine,
    source: &S,
    profile: CanvasProfile,
) {
    engine.replace_fold_compaction_overrides(Default::default(), false);
    engine.clear_view_layout_overrides(None, false);
    engine.reset_profile_preserving_view(profile);
    engine.sync(source);
}

/// Build all first-level color indices once per topology revision. Each root
/// starts at zero. Summary owners inherit the earliest covered sibling's index.
/// Linear in nodes plus target memberships, including on unindexed sources.
pub fn document_root_branch_indices<S: GraphSource + ?Sized>(
    source: &S,
) -> FxHashMap<NodeId, usize> {
    let mut indices = FxHashMap::default();
    let caps = source.index_capabilities();
    let mut summaries = Vec::new();
    if caps.branch_children && caps.branch_summaries {
        source.for_each_branch_child(None, &mut |root| {
            let mut index = 0;
            source.for_each_branch_child(Some(root), &mut |id| {
                indices.insert(id, index);
                index += 1;
            });
            source.for_each_branch_summary_child(root, &mut |owner| summaries.push(owner));
        });
    } else {
        let mut roots = FxHashSet::default();
        let mut children = Vec::new();
        source.for_each_node(&mut |n| {
            if let Some(parent) = n.branch_parent {
                children.push((n.sibling_order, n.id, parent));
            } else if n.branch_summary.is_some() {
                summaries.push(n.id);
            } else {
                roots.insert(n.id);
            }
        });
        children.retain(|&(_, _, parent)| roots.contains(&parent));
        // Stable byte passes order fixed-width keys without a scan per root.
        let mut buckets: [Vec<_>; 256] = std::array::from_fn(|_| Vec::new());
        for byte in 0..24 {
            for (order, id, parent) in children.drain(..) {
                let digit = if byte < 16 {
                    id.as_u128().to_le_bytes()[byte]
                } else {
                    (order ^ i64::MIN).to_le_bytes()[byte - 16]
                };
                buckets[usize::from(digit)].push((order, id, parent));
            }
            for bucket in &mut buckets {
                children.append(bucket);
            }
        }
        let mut counts = FxHashMap::default();
        for (_, id, parent) in children {
            let count = counts.entry(parent).or_insert(0);
            indices.insert(id, *count);
            *count += 1;
        }
    }
    for owner in summaries {
        if let Some(summary) = source.node(owner).and_then(|n| n.branch_summary)
            && let Some(index) = summary
                .targets
                .iter()
                .filter_map(|id| indices.get(id))
                .copied()
                .min()
        {
            indices.insert(owner, index);
        }
    }
    indices
}

/// Position among all ordinary children of the document root, across both wings.
/// A first-level summary shares the color of its first target in document order.
pub fn document_root_branch_index<S: GraphSource + ?Sized>(
    source: &S,
    root_branch: NodeId,
) -> Option<usize> {
    let branch = source.node(root_branch)?;
    let root = branch.hierarchy_parent()?;
    if source.node(root)?.hierarchy_parent().is_some() {
        return None;
    }
    let first = match branch.branch_summary {
        Some(range) => {
            range
                .targets
                .iter()
                .filter_map(|&id| source.node(id).map(|n| (n.sibling_order, id)))
                .min()?
                .1
        }
        None => root_branch,
    };
    let mut result = None;
    let mut index = 0;
    source.for_each_branch_child(Some(root), &mut |id| {
        if id == first {
            result = Some(index);
        }
        index += 1;
    });
    result
}

fn bounded(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// Color choices that can be swapped independently of the layout skeleton.
pub type MindmapPalette = ColorPalette;

// External projections may contain cycles. Stop before revisiting a node, without
// requiring a full node count from sources that don't maintain one.
fn lineage<S: GraphSource + ?Sized>(source: &S, id: NodeId) -> impl Iterator<Item = NodeFacts<'_>> {
    let mut seen = FxHashSet::default();
    let mut next = Some(id);
    std::iter::from_fn(move || {
        let id = next.take().filter(|&id| seen.insert(id))?;
        let node = source.node(id)?;
        next = node.hierarchy_parent();
        Some(node)
    })
}

impl ResolvedEdgeTheme {
    pub fn to_edge_style(self) -> jellyflow::EdgeInkStyle {
        let mut style = jellyflow::EdgeStyle::new()
            .with_color(self.start_color)
            .with_width(self.start_width_px);
        style.target_color = self.target_color.filter(|c| *c != self.start_color);
        style.end_width = self.is_tapered.then_some(self.end_width_px);
        style
    }
}
impl MindmapTheme {
    /// Apply the skeleton's routing, drop orientation and summary shape together.
    pub fn apply_to_profile(&self, profile: &mut CanvasProfile) {
        profile.scene.structural_connectors = self.structural_connector_mode();
        profile.drop.orientation = self.layout().branch_layout_mode();
        profile.scene.summary_bracket_shape = self.skeleton.summary_bracket_shape;
    }

    /// Resolve a fallback stroke in screen coordinates, avoiding double painting.
    #[must_use]
    pub fn resolve_fallback_underline(
        &self,
        node_theme: &ResolvedNodeTheme,
        has_structural_underline: bool,
        screen_rect: ViewRect,
        zoom: f32,
        attachment_override: Option<BranchAttachment>,
    ) -> Option<ResolvedUnderline> {
        if !zoom.is_finite() || zoom <= 0.0 || !screen_rect.is_positive_finite() {
            return None;
        }
        let base_width = node_theme.fallback_underline_width_px(has_structural_underline)?;
        let width_px = (base_width * zoom.sqrt()).clamp(1.0, jellyflow::MAX_STROKE_WIDTH_PX);
        let y = match attachment_override.unwrap_or(self.skeleton.branch.attachment) {
            BranchAttachment::BottomUnderline {
                inset_px,
                baseline_ratio,
                ..
            } => (screen_rect.top()
                + screen_rect.size.height * baseline_ratio.unwrap_or(1.0).clamp(0.0, 1.0)
                - inset_px.max(0.0) * zoom)
                .clamp(screen_rect.top(), screen_rect.bottom()),
            _ => screen_rect.bottom(),
        };
        Some(ResolvedUnderline {
            start: ViewPoint::new(screen_rect.left(), y),
            end: ViewPoint::new(screen_rect.right(), y),
            width_px,
            color: node_theme.accent,
            cap: StrokeCap::Round,
        })
    }

    pub fn to_canvas_palette(&self) -> jellyflow::CanvasPalette {
        let p = &self.palette;
        let base = if p.surface.dark {
            jellyflow::SemanticPalette::dark()
        } else {
            jellyflow::SemanticPalette::light()
        };
        let mut colors = jellyflow::CanvasPalette::from_semantic(jellyflow::SemanticPalette {
            surface: p.surface.background,
            grid: p.surface.grid_color,
            card: p.card_surface,
            ink: p.text_primary,
            muted: p.text_secondary,
            accent: p.accent,
            selection: p.accent,
            focus: p.accent,
            branch_default: p.neutral_trunk,
            ..base
        });
        colors.surface.border = p.card_border;
        colors.labels.border = p.card_border;
        colors.edges.reference = p.reference_edge;
        colors
    }
    pub fn to_canvas_background(&self) -> jellyflow::CanvasBackground {
        use jellyflow::CanvasBackground;
        match self.palette.surface.grid_kind {
            ThemeGridKind::None => CanvasBackground::none(),
            ThemeGridKind::Dots => CanvasBackground::dots(28., 1.),
            ThemeGridKind::Lines => CanvasBackground::lines(28., 1.),
            ThemeGridKind::Cross => CanvasBackground::cross(28., 3., 1.),
        }
    }
    /// Uses the first branch color when no document order is available.
    pub fn to_edge_style(
        &self,
        target: jellyflow::EdgeStyleTarget<'_>,
        base_width: f32,
    ) -> jellyflow::EdgeInkStyle {
        self.to_edge_style_with_index(target, base_width, |_| Some(0))
    }
    /// Supply a cached document-order lookup for rainbow branches. Exits inherit
    /// the complete live style without querying deleted or reordered branches.
    pub fn to_edge_style_with_index(
        &self,
        target: jellyflow::EdgeStyleTarget<'_>,
        base_width: f32,
        mut index: impl FnMut(NodeId) -> Option<usize>,
    ) -> jellyflow::EdgeInkStyle {
        use jellyflow::{EdgeKind, EdgeStyle, EdgeStyleTarget::*};
        let p = &self.palette;
        let base = EdgeStyle::new().with_width(base_width);
        let (depth, root) = match target {
            ExitingEdge { .. } | ExitingTrunk { .. } => return EdgeStyle::new(),
            SharedTrunk { item, .. } => {
                if item.is_root_trunk() {
                    return EdgeStyle::new().with_color(p.neutral_trunk);
                }
                return EdgeStyle::new();
            }
            SummaryBracket { item } => {
                let b =
                    self.resolve_summary_style(item.branch_depth, item.root_branch.and_then(index));
                return base
                    .with_color(b.stroke_color)
                    .with_width(b.stroke_width_px);
            }
            _ if target.kind() == EdgeKind::Reference => {
                let style = base.with_color(p.reference_edge);
                return if self.skeleton.reference_dashed {
                    style.with_dash(7., 5.)
                } else {
                    style.with_solid()
                };
            }
            Edge { item, .. } if item.kind == EdgeKind::Structural => {
                (item.branch_depth, item.root_branch)
            }
            _ => return base,
        };
        self.resolve_edge_style(depth, root.and_then(&mut index).unwrap_or_default())
            .to_edge_style()
    }

    /// Resolve a card in document hierarchy order, including inherited connector
    /// attachments. The second value is the stroke width of an underlined summary.
    pub fn resolve_node_style_for_node<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        cache: &mut BranchPaletteCache,
        id: NodeId,
    ) -> (ResolvedNodeTheme, Option<f32>) {
        let (style, _, stroke) = self.resolve_node_style_with_context(source, cache, id, None);
        (style, stroke)
    }

    /// Resolve a card's style and return its root branch. An active radial layout
    /// takes precedence. Otherwise the nearest ancestor layout determines the
    /// attachment, with the active layout and skeleton layout as fallbacks.
    pub fn resolve_node_style_in_layout<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        cache: &mut BranchPaletteCache,
        node: NodeId,
        active_layout: Option<BranchLayoutMode>,
    ) -> (ResolvedNodeTheme, Option<NodeId>) {
        let (style, branch, _) =
            self.resolve_node_style_with_context(source, cache, node, active_layout);
        (style, branch)
    }

    /// Resolve a topic from a synchronized pane. Unversioned, stale or incomplete
    /// views use the same guarded document walk as [Self::resolve_node_style_in_layout].
    pub fn resolve_node_style_from_view<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
        cache: &mut BranchPaletteCache,
        id: NodeId,
        active_layout: Option<BranchLayoutMode>,
    ) -> (ResolvedNodeTheme, Option<NodeId>) {
        if view.is_spatially_synced_with(source)
            && let Some((depth, root_branch)) = view.branch_metadata(id)
            && let Some(node) = source.node(id)
            && let Some(inherited) = cache.inherited(source, node.hierarchy_parent(), depth)
        {
            let index = root_branch.and_then(|branch| cache.index(source, branch));
            let (style, _) = self.resolve_topic(
                depth,
                index,
                node.branch_summary.is_some(),
                node.container.is_some(),
                BranchOverrides {
                    layout: inherited.layout,
                    attachment: node
                        .branch_connector
                        .and_then(|style| style.attachment)
                        .or(inherited.attachment),
                },
                active_layout,
            );
            return (style, root_branch);
        }
        self.resolve_node_style_in_layout(source, cache, id, active_layout)
    }

    fn resolve_node_style_with_context<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        cache: &mut BranchPaletteCache,
        id: NodeId,
        active_layout: Option<BranchLayoutMode>,
    ) -> (ResolvedNodeTheme, Option<NodeId>, Option<f32>) {
        let mut depth = 0_u16;
        let mut root_branch = None;
        let mut attachment = None;
        let mut summary = false;
        let mut member = false;
        let mut parent_layout = None;
        for node in lineage(source, id) {
            if node.id == id {
                summary = node.branch_summary.is_some();
                member = node.container.is_some();
            } else {
                parent_layout = parent_layout.or(crate::policy::tree_override(node.branch_layout));
            }
            attachment =
                attachment.or_else(|| node.branch_connector.and_then(|style| style.attachment));
            if node.hierarchy_parent().is_some() {
                depth = depth.saturating_add(1);
                root_branch = Some(node.id);
            }
        }
        let index = root_branch.and_then(|branch| cache.index(source, branch));
        let (style, stroke) = self.resolve_topic(
            depth,
            index,
            summary,
            member,
            BranchOverrides {
                layout: parent_layout,
                attachment,
            },
            active_layout,
        );
        (style, root_branch, stroke)
    }

    fn resolve_topic(
        &self,
        depth: u16,
        index: Option<usize>,
        summary: bool,
        member: bool,
        overrides: BranchOverrides,
        active_layout: Option<BranchLayoutMode>,
    ) -> (ResolvedNodeTheme, Option<f32>) {
        let (mut style, summary_stroke) = if summary {
            let style = self.resolve_summary_style(depth, index);
            (style.node, Some(style.stroke_width_px))
        } else {
            let style_depth = if depth == 0 && member { 2 } else { depth };
            (self.resolve_node_style(style_depth, index), None)
        };
        let global = active_layout.unwrap_or(self.skeleton.layout.branch_layout_mode());
        let layout = if global.is_radial() {
            BranchLayoutMode::Radial
        } else {
            overrides.layout.unwrap_or(global)
        };
        let supports_underline = layout.supports_underline();
        if !supports_underline && style.shape == NodeShape::Underline {
            style.shape = NodeShape::Borderless;
            style.underlined = false;
            style.underline_width_px = None;
        } else if !summary
            && depth > 0
            && overrides
                .attachment
                .unwrap_or(self.skeleton.branch.attachment)
                .applies_underline_at(usize::from(depth), supports_underline)
        {
            style.shape = NodeShape::Underline;
            style.underlined = true;
            style.underline_width_px = Some(
                self.resolve_edge_style(depth, index.unwrap_or_default())
                    .end_width_px,
            );
            style.fill = style.fill.with_alpha(0);
            style.border = style.border.with_alpha(0);
            style.border_width_px = 0.;
            style.radius_px = 0.;
        }
        (style, summary_stroke.filter(|_| style.underlined))
    }

    /// Cycle from the inherited route to its alternative, the other explicit
    /// style, an organic trunk, then back to inheritance. A missing node also returns None.
    pub fn cycle_branch_connector_style<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        node: NodeId,
    ) -> Option<BranchConnectorStyle> {
        let mut path = lineage(source, node);
        let card = path.next()?;
        let inherited = path
            .find_map(|ancestor| ancestor.branch_connector?.route)
            .unwrap_or(self.skeleton.branch.route);
        let underline = BranchConnectorStyle::new()
            .with_route(EdgeRoute::mindmap_branch())
            .with_attachment(BranchAttachment::bottom_underline(1));
        let fork = BranchConnectorStyle::new()
            .with_route(EdgeRoute::fork_spine())
            .with_attachment(BranchAttachment::SideCenter);
        let (first, second) = if matches!(inherited, EdgeRoute::ForkSpine { .. }) {
            (underline, fork)
        } else {
            (fork, underline)
        };
        match card.branch_connector {
            None => Some(first),
            Some(style) if style == first => Some(second),
            Some(style) if style == second => Some(
                BranchConnectorStyle::new()
                    .with_route(EdgeRoute::organic_trunk())
                    .with_attachment(BranchAttachment::SideCenter),
            ),
            _ => None,
        }
    }

    #[must_use]
    pub fn with_palette(mut self, palette: MindmapPalette) -> Self {
        self.palette = palette;
        self
    }

    #[must_use]
    pub fn with_skeleton(mut self, skeleton: MindmapSkeleton) -> Self {
        self.skeleton = skeleton;
        self
    }

    pub fn compose(skeleton: MindmapSkeleton, palette: ColorPalette) -> Self {
        Self { skeleton, palette }
    }
    pub fn structural_connector_mode(&self) -> StructuralConnectorMode {
        let branch = self.skeleton.branch;
        StructuralConnectorMode::derived_with_attachment(branch.route, branch.attachment)
    }
    pub fn layout(&self) -> MindmapLayout {
        self.skeleton.layout
    }
    pub fn resolve_branch_color(&self, index: usize) -> ThemeColor {
        let colors = &self.palette.branch_colors;
        if colors.is_empty() || self.skeleton.branch.color_mode == BranchColorMode::Monochrome {
            self.palette.neutral_trunk
        } else {
            colors[index % colors.len()]
        }
    }
    fn accent(&self, depth: u16, index: Option<usize>) -> ThemeColor {
        if depth == 0 {
            return self.palette.accent;
        }
        match self.skeleton.branch.color_mode {
            BranchColorMode::ByDepth => self.resolve_branch_color(usize::from(depth - 1)),
            _ => index.map_or(self.palette.neutral_trunk, |i| self.resolve_branch_color(i)),
        }
    }
    pub fn resolve_edge_style(
        &self,
        branch_depth: u16,
        root_branch_index: usize,
    ) -> ResolvedEdgeTheme {
        let style = self.skeleton.branch;
        let min = bounded(style.min_width_px, 0.1, 128., 1.);
        let root = bounded(style.root_width_px, min, 128., min);
        let decay = bounded(style.depth_decay, 0., 1., 1.);
        let taper = bounded(style.taper_ratio, 0., 1., 1.);
        let depth = branch_depth.max(1);
        let start = (root * decay.powi(i32::from(depth - 1))).max(min);
        let end = (start * taper).max(min);
        let color = self.accent(depth, Some(root_branch_index));
        ResolvedEdgeTheme {
            start_color: color,
            target_color: None,
            start_width_px: start,
            end_width_px: end,
            is_tapered: end < start,
        }
    }
    pub fn resolve_node_style(
        &self,
        branch_depth: u16,
        root_branch_index: Option<usize>,
    ) -> ResolvedNodeTheme {
        let levels = &self.skeleton.levels;
        let style = levels
            .get(usize::from(branch_depth))
            .or_else(|| levels.last())
            .copied()
            .unwrap_or(LevelNodeStyle::new(NodeShape::Card, 15., 500));
        let p = &self.palette;
        let accent = self.accent(branch_depth, root_branch_index);
        let font_size_px = bounded(style.font_size_px, 1., 512., 15.);
        let padding_y_px = bounded(style.padding_y_px, 0., 512., 0.);
        let radius_px = match style.shape {
            NodeShape::RoundedRect { radius_px } => bounded(radius_px, 0., 1024., 0.),
            NodeShape::Pill => font_size_px * 0.5 + padding_y_px,
            NodeShape::Card => 8.,
            _ => 0.,
        };
        let shape = match style.shape {
            NodeShape::RoundedRect { .. } => NodeShape::RoundedRect { radius_px },
            shape => shape,
        };
        let transparent = matches!(shape, NodeShape::Underline | NodeShape::Borderless);
        let (fill, border, text) = if branch_depth == 0 {
            (p.root_fill, p.root_border, p.root_text)
        } else {
            let fill = p
                .card_surface
                .mix(accent, f32::from(style.fill_tint_alpha) / 255.);
            let border = if shape == NodeShape::Card {
                p.card_border
            } else {
                accent
            };
            (fill, border, p.text_primary)
        };
        let clear = ThemeColor::rgba(0, 0, 0, 0);
        ResolvedNodeTheme {
            shape,
            fill: if transparent {
                clear
            } else {
                style.fill.unwrap_or(fill)
            },
            border: if transparent {
                clear
            } else {
                style.border.unwrap_or(border)
            },
            text: style.text.unwrap_or(text),
            accent,
            font_size_px,
            font_weight: style.font_weight.clamp(1, 1000),
            padding_x_px: bounded(style.padding_x_px, 0., 512., 0.),
            padding_y_px,
            border_width_px: if transparent {
                0.
            } else {
                bounded(style.border_width_px, 0., 128., 0.)
            },
            radius_px,
            underlined: shape == NodeShape::Underline,
            underline_width_px: (shape == NodeShape::Underline).then(|| {
                self.resolve_edge_style(branch_depth, root_branch_index.unwrap_or_default())
                    .end_width_px
            }),
        }
    }
    pub fn resolve_summary_style(
        &self,
        branch_depth: u16,
        root_branch_index: Option<usize>,
    ) -> ResolvedSummaryTheme {
        let node = self.resolve_node_style(branch_depth, root_branch_index);
        let edge = self.resolve_edge_style(branch_depth, root_branch_index.unwrap_or_default());
        ResolvedSummaryTheme {
            stroke_color: node.accent,
            stroke_width_px: edge.end_width_px,
            node,
        }
    }
    pub fn organic_underline_light() -> Self {
        Self::compose(
            MindmapSkeleton::organic_underline(),
            ColorPalette::botanical_light(),
        )
    }
    pub fn organic_underline_dark() -> Self {
        Self::compose(
            MindmapSkeleton::organic_underline(),
            ColorPalette::midnight_dark(),
        )
    }
    pub fn balanced_rainbow() -> Self {
        Self::balanced_rainbow_light()
    }
    pub fn balanced_rainbow_light() -> Self {
        Self::compose(
            MindmapSkeleton::balanced_pills(),
            ColorPalette::nordic_light(),
        )
    }
    /// Tapered, colored branches on a common stem, with the balanced layout.
    pub fn organic_trunk_rainbow() -> Self {
        let mut theme = Self::balanced_rainbow_light();
        theme.skeleton.name = "Organic Trunk Rainbow".into();
        theme.skeleton.branch.route = EdgeRoute::organic_trunk();
        theme
    }
    pub fn structured_study() -> Self {
        Self::study_cards_light()
    }
    pub fn study_cards_light() -> Self {
        Self::compose(MindmapSkeleton::study_cards(), ColorPalette::nordic_light())
    }
    pub fn org_chart_clean() -> Self {
        Self::org_chart_light()
    }
    pub fn org_chart_light() -> Self {
        Self::compose(MindmapSkeleton::org_chart(), ColorPalette::monochrome_ink())
    }
    pub fn radial_bloom_dark() -> Self {
        Self::compose(
            MindmapSkeleton::radial_bloom(),
            ColorPalette::midnight_dark(),
        )
    }
}

fn curve(curvature: f32) -> EdgeRoute {
    EdgeRoute::MindmapBranch {
        curvature,
        underline: false,
    }
}

fn root_style(shape: NodeShape) -> LevelNodeStyle {
    LevelNodeStyle::new(shape, 24., 700).with_padding(24., 13.)
}

impl MindmapSkeleton {
    pub fn new(
        name: impl Into<String>,
        layout: MindmapLayout,
        branch: BranchStrokeStyle,
        levels: Vec<LevelNodeStyle>,
    ) -> Self {
        Self {
            name: name.into(),
            layout,
            branch,
            levels,
            reference_route: EdgeRoute::bezier(),
            reference_dashed: true,
            summary_bracket_shape: SummaryBracketShape::CurlyBrace,
        }
    }
    #[must_use]
    pub fn with_layout(mut self, layout: MindmapLayout) -> Self {
        self.layout = layout;
        self
    }
    pub fn organic_underline() -> Self {
        Self::new(
            "Organic Underline",
            MindmapLayout::Bilateral,
            BranchStrokeStyle::new(curve(0.52), BranchAttachment::bottom_underline(1))
                .with_widths(5.5, 1.8, 0.74, 0.68),
            vec![
                root_style(NodeShape::Pill),
                LevelNodeStyle::new(NodeShape::Underline, 19., 650).with_padding(10., 7.),
                LevelNodeStyle::new(NodeShape::Underline, 15., 500).with_padding(8., 5.),
            ],
        )
    }
    pub fn balanced_pills() -> Self {
        Self::new(
            "Balanced Pills",
            MindmapLayout::Bilateral,
            BranchStrokeStyle::new(curve(0.45), BranchAttachment::bottom_underline(2))
                .with_widths(4., 1.6, 0.78, 0.85),
            vec![
                root_style(NodeShape::Pill),
                LevelNodeStyle::new(NodeShape::RoundedRect { radius_px: 12. }, 18., 600)
                    .with_padding(16., 9.)
                    .with_tint(36),
                LevelNodeStyle::new(NodeShape::Underline, 15., 500).with_padding(8., 5.),
            ],
        )
    }
    pub fn structured_fork() -> Self {
        Self::study_cards()
    }
    pub fn study_cards() -> Self {
        let mut skeleton = Self::new(
            "Structured Fork",
            MindmapLayout::Bilateral,
            BranchStrokeStyle::new(EdgeRoute::fork_spine(), BranchAttachment::SideCenter)
                .with_widths(2.5, 1.5, 0.85, 1.)
                .with_color_mode(BranchColorMode::ByDepth),
            vec![
                root_style(NodeShape::Card),
                LevelNodeStyle::new(NodeShape::Card, 17., 600)
                    .with_padding(16., 10.)
                    .with_tint(20),
                LevelNodeStyle::new(NodeShape::Card, 15., 450),
            ],
        );
        skeleton.summary_bracket_shape = SummaryBracketShape::SquareBracket;
        skeleton
    }
    pub fn org_chart() -> Self {
        let shape = NodeShape::RoundedRect { radius_px: 8. };
        let mut skeleton = Self::new(
            "Org Chart",
            MindmapLayout::TopDown,
            BranchStrokeStyle::new(EdgeRoute::fork_spine(), BranchAttachment::SideCenter)
                .with_widths(2., 1.5, 0.9, 1.)
                .with_color_mode(BranchColorMode::Monochrome),
            vec![
                root_style(shape),
                LevelNodeStyle::new(shape, 17., 600).with_padding(18., 10.),
                LevelNodeStyle::new(shape, 15., 500),
            ],
        );
        skeleton.summary_bracket_shape = SummaryBracketShape::StraightBar;
        skeleton
    }
    pub fn radial_orbit() -> Self {
        Self::radial_bloom()
    }
    pub fn radial_bloom() -> Self {
        Self::new(
            "Radial Bloom",
            MindmapLayout::Radial(MindmapRadialOptions::default()),
            BranchStrokeStyle::new(
                curve(0.35),
                BranchAttachment::Floating(FloatingStrategy::RectIntersection),
            )
            .with_widths(5., 1.6, 0.75, 0.65),
            vec![
                root_style(NodeShape::Pill),
                LevelNodeStyle::new(NodeShape::RoundedRect { radius_px: 14. }, 18., 650)
                    .with_padding(16., 9.)
                    .with_tint(32),
                LevelNodeStyle::new(NodeShape::Borderless, 15., 500).with_padding(6., 4.),
            ],
        )
    }
}

impl Default for ColorPalette {
    fn default() -> Self {
        Self::nordic_light()
    }
}

impl ColorPalette {
    /// Start with a named surface and branch colors, then customize individual roles.
    pub fn new(
        name: impl Into<String>,
        surface: CanvasSurfaceStyle,
        branch_colors: Vec<ThemeColor>,
    ) -> Self {
        Self {
            name: name.into(),
            surface,
            branch_colors,
            ..Self::default()
        }
    }

    pub fn nordic_light() -> Self {
        let rgb = ThemeColor::from_hex;
        Self {
            name: "Nordic Light".into(),
            surface: CanvasSurfaceStyle::new(rgb(0xf6f8fc), false)
                .with_grid(ThemeGridKind::Dots, rgb(0xdce3ef)),
            root_fill: rgb(0x253957),
            root_text: rgb(0xffffff),
            root_border: rgb(0x192e4c),
            branch_colors: [0x3975cb, 0x078d86, 0xd57538, 0x8b61bc, 0xc75477, 0x619435]
                .map(rgb)
                .into(),
            neutral_trunk: rgb(0x73849e),
            text_primary: rgb(0x182a43),
            text_secondary: rgb(0x50617b),
            card_surface: rgb(0xffffff),
            card_border: rgb(0xcdd7e7),
            reference_edge: rgb(0x8274a9),
            accent: rgb(0x3269c5),
        }
    }
    pub fn botanical_light() -> Self {
        let rgb = ThemeColor::from_hex;
        Self {
            name: "Botanical Light".into(),
            surface: CanvasSurfaceStyle::new(rgb(0xfafbf4), false),
            root_fill: rgb(0x204d40),
            root_text: rgb(0xf9fff5),
            root_border: rgb(0x173f35),
            branch_colors: [0x328264, 0xc5663e, 0x648736, 0x367fa0, 0xb24d69, 0x8971b0]
                .map(rgb)
                .into(),
            neutral_trunk: rgb(0x718c79),
            text_primary: rgb(0x1f382b),
            text_secondary: rgb(0x536b5b),
            card_surface: rgb(0xfffffa),
            card_border: rgb(0xd3dfcd),
            reference_edge: rgb(0x977256),
            accent: rgb(0x187553),
        }
    }
    pub fn midnight_dark() -> Self {
        let rgb = ThemeColor::from_hex;
        Self {
            name: "Midnight Dark".into(),
            surface: CanvasSurfaceStyle::new(rgb(0x101623), true)
                .with_grid(ThemeGridKind::Dots, rgb(0x273347)),
            root_fill: rgb(0xb8ceff),
            root_text: rgb(0x101831),
            root_border: rgb(0xd4e4ff),
            branch_colors: [0x87b5ff, 0x67d4b3, 0xffb272, 0xc69efa, 0xff92b2, 0xcbdf7c]
                .map(rgb)
                .into(),
            neutral_trunk: rgb(0x899dbb),
            text_primary: rgb(0xf1f5ff),
            text_secondary: rgb(0xbdcbe3),
            card_surface: rgb(0x1b2538),
            card_border: rgb(0x42526c),
            reference_edge: rgb(0xc4aadf),
            accent: rgb(0x96caff),
        }
    }
    pub fn monochrome_ink() -> Self {
        let rgb = ThemeColor::from_hex;
        Self {
            name: "Monochrome Ink".into(),
            surface: CanvasSurfaceStyle::new(rgb(0xf9f9f9), false),
            root_fill: rgb(0x232323),
            root_text: rgb(0xffffff),
            root_border: rgb(0x151515),
            branch_colors: vec![rgb(0x545454)],
            neutral_trunk: rgb(0x545454),
            text_primary: rgb(0x232323),
            text_secondary: rgb(0x616161),
            card_surface: rgb(0xffffff),
            card_border: rgb(0xc9c9c9),
            reference_edge: rgb(0x808080),
            accent: rgb(0x333333),
        }
    }
}
