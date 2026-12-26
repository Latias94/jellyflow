use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

use crate::geometry::{CanvasRect, ViewPoint, ViewRect, ViewSize};
use crate::ids::{EdgeId, NodeId, PortId};
use crate::interaction::{DropIntent, InteractionPresentation, ResizeHandle};
use crate::model::{BranchSide, EdgeEndpoint, HandlePosition};
use crate::policy::GraphPolicy;
use crate::profile::CanvasProfile;
use crate::store::GraphSource;
use crate::view::{CanvasView, LiveEdgeRoutes, LiveNodeRects};
use crate::viewport::ViewportTransform;

use super::{
    BendHandleItem, CanvasPaintLayer, EdgeLabelItem, NodeLod, ReconnectKnobItem,
    RenderLayoutOptions, RenderLayoutPlan, ResizeHandleItem, push_resize_handles,
    shows_resize_handles, viewport_rect,
};

/// Stable host identity across frame publications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HostPartId(pub u64);

/// Identity of the precise interactive part under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CanvasPart {
    Canvas,
    Occluder,
    MiniMap,
    Overlay(OverlayId),
    OffscreenIndicator {
        representative: NodeId,
    },
    Node(NodeId),
    Port {
        node: NodeId,
        port: PortId,
    },
    NodeResizeHandle {
        node: NodeId,
        handle: ResizeHandle,
    },
    GroupResizeHandle(ResizeHandle),
    NodeConnectHandle {
        node: NodeId,
        side: HandlePosition,
    },
    NodeAdornment {
        node: NodeId,
        slot: u32,
    },
    DropBadge {
        node: NodeId,
        side: BranchSide,
    },
    Edge(crate::ViewEdgeId),
    EdgeLabel {
        edge: EdgeId,
        slot: usize,
    },
    /// The current center handle occupies slot zero.
    EdgeBendHandle {
        edge: EdgeId,
        waypoint: usize,
    },
    EdgeReconnectKnob {
        edge: EdgeId,
        end: EdgeEndpoint,
    },
    BranchReconnectKnob(NodeId),
    SummaryBracket(NodeId),
    Host(HostPartId),
}

impl CanvasPart {
    /// Resolves label slots individually for gestures that edit the measured part.
    #[must_use]
    pub const fn precise_target(self) -> HitTarget {
        match self {
            Self::EdgeLabel { edge, slot } => HitTarget::EdgeLabel(edge, slot),
            _ => self.target(),
        }
    }

    #[must_use]
    pub const fn target(self) -> HitTarget {
        match self {
            Self::Canvas | Self::Host(_) => HitTarget::Background,
            Self::BranchReconnectKnob(child) => HitTarget::StructuralBranch(child),
            Self::SummaryBracket(id) => HitTarget::SummaryBracket(id),
            Self::Occluder => HitTarget::Occluder,
            Self::MiniMap => HitTarget::MiniMap,
            Self::Overlay(id) => HitTarget::Overlay(id),
            Self::OffscreenIndicator { representative } => {
                HitTarget::OffscreenIndicator(representative)
            }
            Self::Node(node) => HitTarget::Node(node),
            Self::Port { port, .. } => HitTarget::Port(port),
            Self::NodeResizeHandle { node, handle } => HitTarget::Resize(node, handle),
            Self::GroupResizeHandle(handle) => HitTarget::GroupResize(handle),
            Self::NodeConnectHandle { node, side } => HitTarget::Connect(node, side),
            Self::NodeAdornment { node, slot } => HitTarget::NodeAdornment(node, slot),
            Self::DropBadge { node, side } => HitTarget::DropBadge(node, side),
            Self::Edge(crate::ViewEdgeId::Authored(edge)) | Self::EdgeLabel { edge, .. } => {
                HitTarget::Edge(edge)
            }
            Self::Edge(crate::ViewEdgeId::Structural(child)) => HitTarget::StructuralBranch(child),
            Self::EdgeBendHandle { edge, .. } => HitTarget::Bend(edge),
            Self::EdgeReconnectKnob { edge, end } => HitTarget::Reconnect(edge, end),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct HitDetail {
    pub target: HitTarget,
    pub part: CanvasPart,
    pub bounds: Option<ViewRect>,
    pub frame_rev: u64,
}

/// A host-supplied identifier for interactive overlay geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OverlayId(u64);

impl OverlayId {
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }
}

/// A connection affordance outside a card, with a screen-space paint and hit radius.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct NodeConnectHandleItem {
    pub node: NodeId,
    pub side: HandlePosition,
    pub screen_pos: ViewPoint,
    pub radius_px: f32,
    pub hit_radius_px: f32,
    pub hover_progress: f32,
}

/// The interactive target at a screen point, including canvas chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum HitTarget {
    /// Persistent host UI owns this point.
    Occluder,
    MiniMap,
    Overlay(OverlayId),
    OffscreenIndicator(NodeId),
    SummaryBracket(NodeId),
    Resize(NodeId, ResizeHandle),
    GroupResize(ResizeHandle),
    Bend(EdgeId),
    Reconnect(EdgeId, EdgeEndpoint),
    Connect(NodeId, HandlePosition),
    DropBadge(NodeId, BranchSide),
    Port(PortId),
    NodeAdornment(NodeId, u32),
    Node(NodeId),
    Edge(EdgeId),
    EdgeLabel(EdgeId, usize),
    StructuralBranch(NodeId),
    #[default]
    Background,
}

impl HitTarget {
    /// Returns the existing node directly represented by a node part or port.
    #[must_use]
    pub fn owner_node<S: GraphSource + ?Sized>(&self, source: &S) -> Option<NodeId> {
        let node = match *self {
            Self::Node(node)
            | Self::Resize(node, _)
            | Self::Connect(node, _)
            | Self::NodeAdornment(node, _)
            | Self::DropBadge(node, _) => node,
            Self::Port(port) => source.port(port)?.node,
            Self::StructuralBranch(child) => {
                source.node(child)?.branch_parent?;
                return Some(child);
            }
            _ => return None,
        };
        source.node(node).map(|_| node)
    }

    /// Check document membership for graph targets. Host overlays are view-local.
    #[must_use]
    pub fn exists_in<S: GraphSource + ?Sized>(&self, source: &S) -> bool {
        match *self {
            Self::Background
            | Self::Occluder
            | Self::MiniMap
            | Self::Overlay(_)
            | Self::GroupResize(_) => true,
            Self::OffscreenIndicator(id)
            | Self::SummaryBracket(id)
            | Self::Node(id)
            | Self::Resize(id, _)
            | Self::Connect(id, _)
            | Self::NodeAdornment(id, _)
            | Self::DropBadge(id, _) => source.node(id).is_some(),
            Self::Port(id) => source
                .port(id)
                .is_some_and(|port| source.node(port.node).is_some()),
            Self::Edge(id) | Self::Bend(id) | Self::Reconnect(id, _) => source.edge(id).is_some(),
            Self::EdgeLabel(id, slot) => source
                .edge(id)
                .is_some_and(|facts| facts.label_at(slot).is_some()),
            Self::StructuralBranch(child) => source
                .node(child)
                .and_then(|node| node.branch_parent)
                .is_some(),
        }
    }
}

/// Optional graph entity that owns a host overlay, allowing hover state to stay anchored
/// while the pointer interacts with the overlay.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub enum OverlayOwner {
    /// Unowned overlay; hovering it clears card and edge hover.
    #[default]
    None,
    /// Node-owned overlay, carrying the owning node's current screen bounds to bridge the gap.
    Node(NodeId, ViewRect),
    /// Authored-edge-owned overlay; hovering it retains `hovered_edge` and `hovered_edge_midpoint`.
    Edge(EdgeId),
}

impl From<Option<(NodeId, ViewRect)>> for OverlayOwner {
    fn from(owner: Option<(NodeId, ViewRect)>) -> Self {
        match owner {
            Some((node, bounds)) => Self::Node(node, bounds),
            None => Self::None,
        }
    }
}

impl From<(NodeId, ViewRect)> for OverlayOwner {
    fn from((node, bounds): (NodeId, ViewRect)) -> Self {
        Self::Node(node, bounds)
    }
}

impl From<EdgeId> for OverlayOwner {
    fn from(edge: EdgeId) -> Self {
        Self::Edge(edge)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlayHitOwner {
    None,
    Node(NodeId),
    Edge(EdgeId),
}

impl OverlayHitOwner {
    const fn node(self) -> Option<NodeId> {
        match self {
            Self::Node(node) => Some(node),
            Self::None | Self::Edge(_) => None,
        }
    }

    const fn edge(self) -> Option<EdgeId> {
        match self {
            Self::Edge(edge) => Some(edge),
            Self::None | Self::Node(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct OverlayHit {
    id: OverlayId,
    bounds: ViewRect,
    owner: OverlayHitOwner,
    bridge: Option<HoverBridge>,
}

impl OverlayHit {
    fn new(id: OverlayId, bounds: ViewRect, owner: OverlayOwner) -> Self {
        let (owner, bridge) = match owner {
            OverlayOwner::None => (OverlayHitOwner::None, None),
            OverlayOwner::Node(node, rect) => (
                OverlayHitOwner::Node(node),
                rect.is_positive_finite()
                    .then(|| bridge_between(rect, bounds)),
            ),
            OverlayOwner::Edge(edge) => (OverlayHitOwner::Edge(edge), None),
        };
        Self {
            id,
            bounds,
            owner,
            bridge,
        }
    }
}

// Preserve registration order across replacements without shifting the tail.
#[derive(Debug, Clone, Default, PartialEq)]
struct Overlays {
    slots: Vec<Option<OverlayHit>>,
    index: FxHashMap<OverlayId, usize>,
}
impl Overlays {
    fn iter(&self) -> impl DoubleEndedIterator<Item = &OverlayHit> {
        self.slots.iter().flatten()
    }
    fn clear(&mut self) {
        self.slots.clear();
        self.index.clear();
    }
    fn is_empty(&self) -> bool {
        self.index.is_empty()
    }
    fn retain(&mut self, mut keep: impl FnMut(&OverlayHit) -> bool) {
        self.slots.retain(|o| o.as_ref().is_some_and(&mut keep));
        self.index.clear();
        self.index.extend(
            self.slots
                .iter()
                .flatten()
                .enumerate()
                .map(|(i, o)| (o.id, i)),
        );
    }
    fn register(&mut self, id: OverlayId, bounds: ViewRect, owner: OverlayOwner) {
        if let Some(i) = self.index.remove(&id) {
            self.slots[i] = None;
        }
        if bounds.is_positive_finite() {
            self.index.insert(id, self.slots.len());
            self.slots.push(Some(OverlayHit::new(id, bounds, owner)));
        }
        if self.slots.len() > self.index.len() * 2 + 32 {
            self.retain(|_| true);
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct HitGeometry {
    pub(super) chrome: FrameChrome,
    edge_midpoint: Option<(EdgeId, ViewPoint)>,
    brackets: Vec<(NodeId, Arc<crate::FlattenedEdgePath>)>,
    document: crate::DocumentKey,
    source_revision: Option<crate::GraphRevisions>,
    scene_rev: u64,
    viewport: ViewportTransform,
    lod: NodeLod,
    options: RenderLayoutOptions,
    minimap: Option<ViewRect>,
    drop_badge: Option<(NodeId, BranchSide, ViewRect)>,
    hulls: crate::view::FrameHulls,
    node_overrides: LiveNodeRects,
    dragging_nodes: FxHashSet<NodeId>,
    resizing_nodes: FxHashSet<NodeId>,
    edge_overrides: LiveEdgeRoutes,
    structural: crate::view::LiveStructuralRoutes,
    pub(super) handle_radius: f32,
    port_radius: f32,
    edge_radius: f32,
    min_node_hit_size_px: Option<f32>,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct FrameChrome {
    pub(super) candidates: Vec<(super::OffscreenIndicatorItem, f32)>,
    pub(super) obstacles: Vec<ViewRect>,
    pub(crate) resize: Vec<ResizeHandleItem>,
    pub(super) resize_bands: Vec<(CanvasPart, ViewRect)>,
    pub(crate) group_resize: Vec<ResizeHandleItem>,
    pub(crate) bends: Vec<BendHandleItem>,
    pub(crate) reconnect: Vec<ReconnectKnobItem>,
    pub(super) branch_handles: Vec<(NodeId, ViewPoint)>,
    pub(crate) connects: Vec<NodeConnectHandleItem>,
    pub(super) labels: Vec<EdgeLabelItem>,
    label_slots: FxHashSet<LabelKey>,

    bands_scratch: BandScratch,
    pub(super) cluster_grid: rustc_hash::FxHashMap<(i64, i64), usize>,
    pub(super) cluster_links: Vec<Option<usize>>,
    pub(super) indicators: Vec<super::OffscreenIndicatorItem>,
    connect_bridges: Vec<ConnectBridge>,
}
impl std::ops::Deref for HitGeometry {
    type Target = FrameChrome;
    fn deref(&self) -> &FrameChrome {
        &self.chrome
    }
}
#[derive(Debug, PartialEq)]
struct DeferredChrome {
    policy: GraphPolicy,
    options: RenderLayoutOptions,
    presentation: InteractionPresentation,
}

/// Screen-space placement independent of canonical node measurement.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct AdornmentPlacement {
    pub anchor: (f32, f32),
    pub offset_px: ViewPoint,
    pub align: (f32, f32),
}

impl AdornmentPlacement {
    #[must_use]
    pub fn side(anchor: (f32, f32), align: (f32, f32)) -> Self {
        Self {
            anchor,
            align,
            offset_px: ViewPoint::default(),
        }
    }

    #[must_use]
    pub fn right_center() -> Self {
        Self::side((1.0, 0.5), (0.5, 0.5))
    }

    #[must_use]
    pub fn top_right() -> Self {
        Self::side((1.0, 0.0), (0.5, 0.5))
    }

    #[must_use]
    pub const fn with_offset_px(mut self, offset_px: ViewPoint) -> Self {
        self.offset_px = offset_px;
        self
    }

    #[must_use]
    pub fn resolve_top_left(self, node: ViewRect, size: ViewSize) -> ViewPoint {
        ViewPoint::new(
            node.origin.x + self.anchor.0 * node.size.width + self.offset_px.x
                - self.align.0 * size.width,
            node.origin.y + self.anchor.1 * node.size.height + self.offset_px.y
                - self.align.1 * size.height,
        )
    }
}

type LabelKey = (EdgeId, usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum AdornmentRole {
    #[default]
    Default,
    GroupHeader,
}

/// An absent override uses the canonical geometry for this representative.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IndicatorOverride {
    Visible(ViewRect),
    Suppressed,
}

/// Native hit regions collected after the final layout pass.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct FrameHits {
    chrome_hints: FxHashMap<NodeId, crate::NodeChromeHint>,
    overlays: Overlays,
    painted: FxHashSet<EdgeId>,
    valid: FxHashSet<LabelKey>,
    eligible: FxHashSet<NodeId>,
    entries: Vec<(EdgeId, ViewRect)>,
    visual_rects: Vec<ViewRect>,
    slots: Vec<usize>,
    index: FxHashMap<LabelKey, (usize, u64)>,
    suppressed: FxHashSet<LabelKey>,
    order: u64,
    host_parts: FxHashMap<HostPartId, (ViewRect, CanvasPaintLayer, u64)>,
    adornments: FxHashMap<(NodeId, u32), (ViewRect, u64)>,
    native_indicators: bool,
    indicators: FxHashMap<NodeId, IndicatorOverride>,
    headers: FxHashMap<(NodeId, u32), ViewRect>,
    passive_headers: Vec<ViewRect>,
    editor: Option<ViewRect>,
}

impl FrameHits {
    pub fn set_node_chrome_hint(&mut self, id: NodeId, hint: crate::NodeChromeHint) {
        self.chrome_hints.insert(id, hint);
    }
    pub fn node_chrome_hint(&self, id: NodeId) -> Option<crate::NodeChromeHint> {
        self.chrome_hints.get(&id).copied()
    }
    pub fn clear(&mut self) {
        self.chrome_hints.clear();
        self.order = 0;
        self.index.clear();
        self.suppressed.clear();
        self.entries.clear();
        self.visual_rects.clear();
        self.slots.clear();
        self.host_parts.clear();
        self.adornments.clear();
        self.headers.clear();
        self.passive_headers.clear();
        self.editor = None;
        self.native_indicators = false;
        self.indicators.clear();
        self.overlays.clear();
        self.valid.clear();
        self.eligible.clear();
    }
    pub fn push_overlay(
        &mut self,
        id: OverlayId,
        bounds: ViewRect,
        owner: Option<(NodeId, ViewRect)>,
    ) {
        self.push_overlay_with_owner(id, bounds, OverlayOwner::from(owner));
    }

    /// Registers a frame-local overlay owned by an authored edge, keeping `hovered_edge` and
    /// `hovered_edge_midpoint` anchored while the pointer moves onto the overlay.
    pub fn push_edge_overlay(&mut self, id: OverlayId, bounds: ViewRect, edge: EdgeId) {
        self.push_overlay_with_owner(id, bounds, OverlayOwner::Edge(edge));
    }

    /// Registers a frame-local overlay with an explicit [`OverlayOwner`].
    pub fn push_overlay_with_owner(
        &mut self,
        id: OverlayId,
        bounds: ViewRect,
        owner: OverlayOwner,
    ) {
        self.overlays.register(id, bounds, owner);
    }

    pub fn label_debug_rects(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.entries.iter().map(|entry| entry.1)
    }
    pub fn adornment_debug_rects(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.adornments.values().map(|entry| entry.0)
    }
    pub fn host_part_debug_rects(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.host_parts.values().map(|entry| entry.0)
    }

    /// Register a centered minimum hit area for a measured label. A missing label stays suppressed.
    pub fn push_label_with_min_hit(
        &mut self,
        edge: EdgeId,
        label_index: usize,
        rect: Option<ViewRect>,
        min_hit: ViewSize,
    ) {
        self.push_label_rects(
            edge,
            label_index,
            rect,
            rect.map(|r| r.expand_to_min_size(min_hit)),
        );
    }

    /// Register explicit visual and clipped hit rectangles for a measured label.
    /// A missing visual rectangle suppresses the anchor fallback.
    pub fn push_label_with_hit(
        &mut self,
        edge: EdgeId,
        label_index: usize,
        visual: Option<ViewRect>,
        hit: Option<ViewRect>,
    ) {
        self.push_label_rects(edge, label_index, visual, hit);
    }

    /// A missing rectangle explicitly suppresses the anchor fallback.
    pub fn push_label(&mut self, edge: EdgeId, label_index: usize, rect: Option<ViewRect>) {
        self.push_label_rects(edge, label_index, rect, rect);
    }

    fn push_label_rects(
        &mut self,
        edge: EdgeId,
        label_index: usize,
        visual: Option<ViewRect>,
        hit: Option<ViewRect>,
    ) {
        let key = (edge, label_index);
        if visual.is_none() {
            self.suppressed.insert(key);
        } else {
            self.suppressed.remove(&key);
        }
        let Some((visual_rect, hit_rect)) = visual
            .filter(|r| r.is_positive_finite())
            .zip(hit.filter(|r| r.is_positive_finite()))
        else {
            if let Some((slot, _)) = self.index.remove(&key) {
                self.entries.swap_remove(slot);
                self.visual_rects.swap_remove(slot);
                self.slots.swap_remove(slot);
                if let Some(&(moved, _)) = self.entries.get(slot) {
                    self.index.get_mut(&(moved, self.slots[slot])).unwrap().0 = slot;
                }
            }
            return;
        };
        self.order += 1;
        if let Some((slot, order)) = self.index.get_mut(&key) {
            self.entries[*slot].1 = hit_rect;
            self.visual_rects[*slot] = visual_rect;
            *order = self.order;
        } else {
            self.index.insert(key, (self.entries.len(), self.order));
            self.entries.push((edge, hit_rect));
            self.visual_rects.push(visual_rect);
            self.slots.push(label_index);
        }
    }

    /// Register a centered minimum hit area in the part's paint layer.
    pub fn push_host_part_with_min_hit(
        &mut self,
        id: HostPartId,
        rect: ViewRect,
        layer: CanvasPaintLayer,
        min_hit: ViewSize,
    ) {
        self.push_host_part(id, rect.expand_to_min_size(min_hit), layer);
    }

    /// Replace a part's bounds. The last registration wins within its paint layer.
    pub fn push_host_part(&mut self, id: HostPartId, rect: ViewRect, layer: CanvasPaintLayer) {
        if rect.is_positive_finite() {
            self.order += 1;
            self.host_parts.insert(id, (rect, layer, self.order));
        } else {
            self.host_parts.remove(&id);
        }
    }

    pub(crate) fn pick_host(
        &self,
        point: ViewPoint,
        layer: CanvasPaintLayer,
    ) -> Option<(HostPartId, ViewRect)> {
        self.host_parts
            .iter()
            .filter(|(_, (rect, paint, _))| *paint == layer && rect.contains_point(point))
            .max_by_key(|(_, (_, _, order))| *order)
            .map(|(&id, &(rect, _, _))| (id, rect))
    }

    pub(crate) fn retains_part(&self, part: CanvasPart, point: ViewPoint) -> bool {
        match part {
            CanvasPart::OffscreenIndicator { representative } => {
                match self.indicator_override(representative) {
                    None => !self.native_indicators,
                    Some(IndicatorOverride::Visible(r)) => r.contains_point(point),
                    Some(IndicatorOverride::Suppressed) => false,
                }
            }
            CanvasPart::Host(id) => {
                let host = |layer| self.pick_host(point, layer).map(|(id, _)| id);
                host(CanvasPaintLayer::AboveForeground)
                    .or_else(|| host(CanvasPaintLayer::AboveBackdrop))
                    .or_else(|| host(CanvasPaintLayer::BehindBackdrop))
                    == Some(id)
            }
            CanvasPart::NodeAdornment { node, slot } => self
                .adornment_rect(node, slot)
                .is_some_and(|rect| rect.contains_point(point)),
            CanvasPart::EdgeLabel { edge, slot } => {
                self.pick_host(point, CanvasPaintLayer::AboveForeground)
                    .is_none()
                    && self
                        .pick_label(point)
                        .is_some_and(|(key, _)| key == (edge, slot))
            }
            _ => true,
        }
    }

    /// Register a centered minimum hit area for a node adornment.
    pub fn push_adornment_with_min_hit(
        &mut self,
        node: NodeId,
        slot: u32,
        rect: ViewRect,
        min_hit: ViewSize,
    ) {
        self.push_adornment(node, slot, rect.expand_to_min_size(min_hit));
    }

    pub fn push_adornment(&mut self, node: NodeId, slot: u32, rect: ViewRect) {
        self.push_adornment_with_role(node, slot, rect, AdornmentRole::Default);
    }
    pub fn push_adornment_with_role(
        &mut self,
        node: NodeId,
        slot: u32,
        rect: ViewRect,
        role: AdornmentRole,
    ) {
        self.push_adornment_rects(node, slot, rect, rect, role);
    }
    /// Register visual geometry independently from minimum touch target expansion.
    pub fn push_adornment_rects(
        &mut self,
        node: NodeId,
        slot: u32,
        visual: ViewRect,
        rect: ViewRect,
        role: AdornmentRole,
    ) {
        if role == AdornmentRole::GroupHeader && visual.is_positive_finite() {
            self.headers.insert((node, slot), visual);
        } else {
            self.headers.remove(&(node, slot));
        }

        if rect.is_positive_finite() {
            self.order += 1;
            self.adornments.insert((node, slot), (rect, self.order));
        } else {
            self.adornments.remove(&(node, slot));
        }
    }

    /// A decorative header can block placement without becoming interactive.
    pub fn push_passive_adornment(&mut self, rect: ViewRect, role: AdornmentRole) {
        if role == AdornmentRole::GroupHeader && rect.is_positive_finite() {
            self.passive_headers.push(rect);
        }
    }
    pub(crate) fn header_rects(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.headers.values().chain(&self.passive_headers).copied()
    }
    pub(super) fn label_reported(&self, edge: EdgeId, slot: usize) -> bool {
        self.index.contains_key(&(edge, slot)) || self.suppressed.contains(&(edge, slot))
    }
    /// Report the active editor in pane-local pixels, including any overhang.
    pub fn push_editor_rect(&mut self, rect: ViewRect) {
        self.editor = rect.is_positive_finite().then_some(rect);
    }
    pub fn editor_rect(&self) -> Option<ViewRect> {
        self.editor
    }
    pub(super) fn label_obstacle_rects(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.entries
            .iter()
            .zip(&self.visual_rects)
            .map(|(&(_, hit), &visual)| visual.union(hit).unwrap_or(hit))
    }
    /// Opt into native hit ownership even on a frame with no indicator slots.
    /// Newly visible pills must await publication before they can receive clicks.
    pub fn use_native_indicators(&mut self) {
        self.native_indicators = true;
    }
    pub(crate) fn has_indicator_overrides(&self) -> bool {
        self.native_indicators || !self.indicators.is_empty()
    }
    pub(crate) fn remove_hover_overlays(&mut self, frame: &super::FramePlan) {
        self.overlays.retain(|overlay| match overlay.owner {
            OverlayHitOwner::None => true,
            OverlayHitOwner::Node(id) => frame.hovered_node_rect.is_none_or(|(node, _)| node != id),
            OverlayHitOwner::Edge(id) => frame
                .hovered_edge_midpoint
                .is_none_or(|(edge, _)| edge != id),
        });
    }
    pub(crate) fn visual_labels(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.visual_rects.iter().copied()
    }
    /// Invalid bounds explicitly suppress this slot until the next frame.
    pub fn push_offscreen_indicator(&mut self, representative: NodeId, rect: ViewRect) {
        let state = if rect.is_positive_finite() {
            IndicatorOverride::Visible(rect)
        } else {
            IndicatorOverride::Suppressed
        };
        self.indicators.insert(representative, state);
    }
    pub fn suppress_offscreen_indicator(&mut self, representative: NodeId) {
        self.indicators
            .insert(representative, IndicatorOverride::Suppressed);
    }
    pub fn indicator_override(&self, representative: NodeId) -> Option<IndicatorOverride> {
        self.indicators.get(&representative).copied()
    }
    pub fn indicator_rect(&self, item: &super::OffscreenIndicatorItem) -> Option<ViewRect> {
        match self.indicator_override(item.representative) {
            Some(IndicatorOverride::Suppressed) => None,
            Some(IndicatorOverride::Visible(r)) => Some(r),
            None => Some(item.screen_rect),
        }
    }

    pub(crate) fn validate_owners(&mut self, frame: &super::FramePlan) {
        self.indicators.retain(|id, _| {
            frame
                .offscreen_indicators()
                .iter()
                .any(|item| item.representative == *id)
        });
        if !self.index.is_empty() || !self.suppressed.is_empty() {
            let mut valid = std::mem::take(&mut self.valid);
            valid.clear();
            valid.extend(
                frame
                    .edge_labels()
                    .iter()
                    .map(|item| (item.edge, item.label_index)),
            );
            for slot in (0..self.entries.len()).rev() {
                let edge = self.entries[slot].0;
                let index = self.slots[slot];
                if !valid.contains(&(edge, index)) {
                    self.push_label(edge, index, None);
                }
            }
            self.suppressed.retain(|key| valid.contains(key));
            valid.clear();
            self.valid = valid;
        }
        if self.adornments.is_empty() && self.overlays.is_empty() {
            return;
        }
        let eligible = &mut self.eligible;
        eligible.clear();
        eligible.extend(
            frame
                .foreground_nodes
                .iter()
                .chain(&frame.backdrop_nodes)
                .filter(|item| item.accepts_adornments())
                .map(|item| item.id),
        );
        self.painted.clear();
        if self.overlays.iter().any(|o| o.owner.edge().is_some()) {
            self.painted.extend(
                frame
                    .edge_plan
                    .resting_edges
                    .iter()
                    .chain(&frame.edge_plan.elevated_edges)
                    .filter_map(|item| item.authored_edge()),
            );
        }
        let painted = &self.painted;
        self.overlays.retain(|o| match o.owner {
            OverlayHitOwner::None => true,
            OverlayHitOwner::Node(node) => eligible.contains(&node),
            OverlayHitOwner::Edge(edge) => painted.contains(&edge),
        });
        self.adornments
            .retain(|(node, _), _| eligible.contains(node));
        eligible.clear();
        self.painted.clear();
    }

    pub(crate) fn adornment_rect(&self, node: NodeId, slot: u32) -> Option<ViewRect> {
        self.adornments.get(&(node, slot)).map(|&(rect, _)| rect)
    }

    pub(crate) fn host_part_rect(&self, id: HostPartId) -> Option<ViewRect> {
        self.host_parts.get(&id).map(|&(rect, _, _)| rect)
    }

    pub(crate) fn has_adornment(&self, node: NodeId, slot: u32) -> bool {
        self.adornments.contains_key(&(node, slot))
    }

    pub(crate) fn label_edges(&self) -> impl Iterator<Item = EdgeId> + '_ {
        self.entries.iter().map(|entry| entry.0)
    }

    fn pick_label(&self, point: ViewPoint) -> Option<(LabelKey, ViewRect)> {
        self.pick_label_where(point, |_, _| true)
    }

    pub(crate) fn pick_label_where(
        &self,
        point: ViewPoint,
        eligible: impl Fn(EdgeId, usize) -> bool,
    ) -> Option<(LabelKey, ViewRect)> {
        let hits = || {
            self.index
                .iter()
                .filter(|(_, (index, _))| self.entries[*index].1.contains_point(point))
                .filter(|((edge, slot), _)| eligible(*edge, *slot))
        };
        if let Some((&key, &(index, _))) = hits()
            .filter(|(_, (index, _))| self.visual_rects[*index].contains_point(point))
            .max_by_key(|(_, (_, order))| *order)
        {
            return Some((key, self.visual_rects[index]));
        }
        hits()
            .filter_map(|(&key, &(index, order))| {
                let distance = self.visual_rects[index].center()?.distance_to(point);
                Some((distance, order, key, self.entries[index].1))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.cmp(&a.1)))
            .map(|(_, _, key, rect)| (key, rect))
    }

    pub(crate) fn bounds(&self, edge: EdgeId, index: usize) -> Option<ViewRect> {
        let &(slot, _) = self.index.get(&(edge, index))?;
        Some(self.entries[slot].1)
    }

    pub(crate) fn visual_rect(&self, edge: EdgeId, index: usize) -> Option<ViewRect> {
        let &(slot, _) = self.index.get(&(edge, index))?;
        Some(self.visual_rects[slot])
    }
}

/// Hit geometry from a completed canvas frame. Stationary cards and wires reuse the view's
/// spatial indexes. Live geometry masks the corresponding stationary entries.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct HitPlan {
    pub(crate) frame_rev: u64,
    pub(crate) geometry: Arc<HitGeometry>,
    deferred: Option<Arc<DeferredChrome>>,
    overlays: Overlays,
    pub(crate) hits: Arc<FrameHits>,
    pub(crate) occluders: Arc<[ViewRect]>,
    pub(crate) clip_changed: bool,
    pub(crate) native_indicators: bool,
    pub(crate) hide_drop_badges: bool,
}

impl Default for HitGeometry {
    fn default() -> Self {
        Self {
            chrome: Default::default(),
            edge_midpoint: None,
            brackets: Default::default(),
            document: crate::DocumentKey::new(Default::default(), None),
            source_revision: Default::default(),
            scene_rev: Default::default(),
            viewport: Default::default(),
            lod: Default::default(),
            options: Default::default(),
            minimap: Default::default(),
            drop_badge: Default::default(),
            hulls: Default::default(),
            node_overrides: Default::default(),
            dragging_nodes: Default::default(),
            resizing_nodes: Default::default(),
            edge_overrides: Default::default(),
            structural: Default::default(),
            handle_radius: Default::default(),
            port_radius: Default::default(),
            edge_radius: Default::default(),
            min_node_hit_size_px: Default::default(),
        }
    }
}
#[derive(Debug, Clone, Default)]
pub(crate) struct ChromeScratch {
    layout: RenderLayoutPlan,
    nodes: Vec<NodeId>,
    bands: BandScratch,
}

impl HitPlan {
    pub(super) fn clear(&mut self) {
        self.frame_rev = 0;
        self.native_indicators = false;
        self.hide_drop_badges = false;
        self.clip_changed = false;
        self.overlays.clear();
        self.deferred = None;
        if let Some(h) = Arc::get_mut(&mut self.hits) {
            h.clear()
        } else {
            self.hits = Default::default()
        }
        if let Some(g) = Arc::get_mut(&mut self.geometry) {
            g.hulls.clear();
            g.node_overrides.clear();
            g.dragging_nodes.clear();
            g.drop_badge = None;
            g.edge_overrides.deferred = None;

            g.edge_overrides.ready.clear();
            g.edge_overrides.culled.clear();
            g.structural.deferred = None;

            g.structural.ready.clear();
            g.structural.culled.clear();
            g.chrome.label_slots.clear();
            g.chrome.candidates.clear();
            g.chrome.obstacles.clear();
            g.brackets.clear();
            g.resizing_nodes.clear();
            g.chrome.resize.clear();
            g.chrome.resize_bands.clear();
            g.chrome.group_resize.clear();
            g.chrome.bends.clear();
            g.chrome.reconnect.clear();
            g.chrome.branch_handles.clear();
            g.chrome.connects.clear();
            g.chrome.labels.clear();
            g.chrome.indicators.clear();
            g.chrome.connect_bridges.clear();
            g.minimap = None;
            g.edge_midpoint = None;
            g.chrome.cluster_grid.clear();
            g.chrome.cluster_links.clear();
            g.document = crate::DocumentKey::new(Default::default(), None);
            g.source_revision = None;
            g.scene_rev = Default::default();
            g.viewport = Default::default();
            g.lod = Default::default();
            g.options = Default::default();
            g.handle_radius = 0.;
            g.port_radius = 0.;
            g.edge_radius = 0.;
            g.min_node_hit_size_px = None;
        } else {
            self.geometry = Default::default()
        }
        if !self.occluders.is_empty() {
            self.occluders = Default::default()
        }
    }

    pub fn label_debug_rects(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.hits.label_debug_rects()
    }
    pub fn adornment_debug_rects(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.hits.adornment_debug_rects()
    }
    pub fn host_part_debug_rects(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.hits.host_part_debug_rects()
    }
    pub fn overlay_debug_rects(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.overlays
            .iter()
            .chain(self.hits.overlays.iter())
            .map(|overlay| overlay.bounds)
    }

    pub(crate) fn hulls(&self) -> &crate::view::FrameHulls {
        &self.geometry.hulls
    }

    pub(crate) fn revalidate_adornments(&mut self, view: &CanvasView) {
        if self
            .hits
            .adornments
            .keys()
            .all(|&(id, _)| self.geometry.adornment_owner(view, id))
        {
            return;
        }
        let geometry = &self.geometry;
        Arc::make_mut(&mut self.hits)
            .adornments
            .retain(|&(id, _), _| geometry.adornment_owner(view, id));
    }

    pub(crate) fn adornment_owner(&self, view: &CanvasView, id: NodeId) -> bool {
        self.geometry.adornment_owner(view, id)
    }

    pub(crate) fn shows_ports(&self, view: &CanvasView, id: NodeId) -> bool {
        let geometry = &self.geometry;
        geometry.options.item_lod(
            view,
            id,
            geometry.lod,
            view.selection().nodes.contains(&id),
            geometry.node_size(view, id),
        ) != NodeLod::Overview
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn build<S: GraphSource + ?Sized>(
        &mut self,
        live: &mut crate::view::LiveGeometry,
        options: RenderLayoutOptions,
        view: &CanvasView,
        source: &S,
        profile: &CanvasProfile,
        layout: &mut RenderLayoutPlan,
        presentation: &InteractionPresentation,
        handles: &ConnectHandles,
        minimap: Option<ViewRect>,
        defer_chrome: bool,
    ) {
        if !defer_chrome {
            // A host can seed a formal frame with a cloned engine input snapshot.
            self.deferred = None;
        }
        self.clip_changed = false;
        let handle_radius = positive_px(profile.scene.handle_hit_radius_px);
        let clip = HandleClip::new(options.viewport_size, &self.occluders, minimap);

        let geometry = Arc::get_mut(&mut self.geometry).expect("exclusive frame geometry");
        let chrome = &mut geometry.chrome;
        if defer_chrome
            && !presentation.has_active_gesture()
            && let Some(edge) = presentation.hovered_edge
        {
            layout.hovered_edge_midpoint = live
                .edges
                .get(&edge)
                .map_or_else(|| view.edge_route(edge), Option::as_ref)
                .filter(|route| !route.proxied)
                .and_then(|route| {
                    layout
                        .viewport
                        .screen_point_for_canvas(route.geometry_midpoint)
                })
                .map(|p| (edge, p));
        }
        clip.cull(layout, handle_radius, &mut chrome.bands_scratch);
        chrome.branch_handles.clear();
        let route_for = |child| {
            live.structural
                .get(&child)
                .map_or_else(|| view.structural_route(child), Option::as_ref)
        };
        if options.show_reconnect_knobs
            && layout.lod != NodeLod::Overview
            && !presentation.gesture_active
        {
            for &child in &view.selection().structural_branches {
                if !source
                    .node(child)
                    .is_some_and(|n| view.can_drag_node(&source.policy(), &n))
                {
                    continue;
                }
                let Some(route) = route_for(child) else {
                    continue;
                };
                let group = |r: &crate::CachedStructuralRoute| {
                    r.trunk_segment.map(|p| {
                        p.group_geometry(r.parent, r.endpoints.source.position, None)
                            .0
                    })
                };
                let key = group(route);
                let occupied = chrome
                    .branch_handles
                    .iter()
                    .filter_map(|&(id, p)| (group(route_for(id)?) == key).then_some(p));
                if let Some(start) =
                    clip.branch_handle(layout.viewport, route, handle_radius, occupied)
                {
                    chrome.branch_handles.push((child, start));
                }
            }
        }
        chrome.connects.clear();
        chrome.connects.extend(handles.visible().copied());
        // A diagonal crossing can temporarily put a different side closest to the
        // pointer. Keep every eligible corridor alive across that frame change.
        chrome.connect_bridges.clear();
        chrome
            .connect_bridges
            .extend(
                handles
                    .candidates
                    .iter()
                    .flatten()
                    .map(|handle| ConnectBridge {
                        card: handles.card,
                        handle: *handle,
                    }),
            );
        let drop_badge = presentation.drop_preview.and_then(|preview| {
            if let DropIntent::AsChild { parent, side } = preview.intent {
                Some((
                    parent,
                    side,
                    crate::ViewportMetrics::new(
                        layout.viewport,
                        layout.viewport_size,
                        profile.camera.safe_insets,
                    )
                    .effective_safe_view_rect()?
                    .clamp_child(project_rect(layout.viewport, preview.badge_rect?)?, 0.),
                ))
            } else {
                None
            }
        });
        geometry.brackets.clear();
        geometry.document = source.document_key();
        geometry.source_revision = source.revisions();
        geometry.scene_rev = view.scene_rev();
        geometry.viewport = layout.viewport;
        geometry.lod = layout.lod;
        geometry.options = options;
        geometry.minimap = minimap;
        geometry.edge_midpoint = layout.hovered_edge_midpoint;
        view.offscreen_indicators(
            source,
            presentation,
            crate::ViewportMetrics::new(
                layout.viewport,
                layout.viewport_size,
                profile.camera.safe_insets,
            ),
            profile.scene.offscreen_indicators,
            profile.gestures.container_drag_header_height,
            clip,
            chrome,
        );
        geometry.drop_badge = drop_badge;
        std::mem::swap(&mut geometry.hulls, &mut live.hulls);
        std::mem::swap(&mut geometry.node_overrides, &mut live.nodes);
        geometry.dragging_nodes.clear();
        geometry.dragging_nodes.extend(&presentation.dragging_nodes);
        geometry.resizing_nodes.clear();
        if let Some(resize) = presentation.resizing_node {
            geometry.resizing_nodes.insert(resize.node);
        }
        if let Some(group) = &presentation.group_resize {
            geometry.resizing_nodes.extend(group.nodes.keys().copied());
        }

        std::mem::swap(&mut geometry.edge_overrides, &mut live.edges);
        std::mem::swap(&mut geometry.structural, &mut live.structural);
        chrome.resize_bands = std::mem::take(&mut layout.resize_bands);
        chrome.resize = std::mem::take(&mut layout.resize_handles);
        chrome.group_resize = std::mem::take(&mut layout.group_resize_handles);
        chrome.bends = std::mem::take(&mut layout.bend_handles);
        chrome.reconnect = std::mem::take(&mut layout.reconnect_knobs);
        chrome.labels = std::mem::take(&mut layout.edge_labels);
        chrome.label_slots.clear();
        chrome.label_slots.extend(
            chrome
                .labels
                .iter()
                .map(|item| (item.edge, item.label_index)),
        );
        geometry.handle_radius = handle_radius;
        geometry.port_radius = positive_px(profile.connection.acquire_radius_px);
        geometry.edge_radius = positive_px(profile.scene.edge_pick_radius_px);
        geometry.min_node_hit_size_px = profile.scene.min_node_hit_size_px;
        self.overlays.clear();
    }

    pub(crate) fn is_deferred(&self) -> bool {
        self.deferred.is_some()
    }

    pub(crate) fn take_presentation(&mut self) -> InteractionPresentation {
        self.deferred
            .as_mut()
            .and_then(Arc::get_mut)
            .map(|chrome| std::mem::take(&mut chrome.presentation))
            .unwrap_or_default()
    }

    pub(super) fn set_deferred_chrome(
        &mut self,
        policy: GraphPolicy,
        options: RenderLayoutOptions,
        presentation: InteractionPresentation,
    ) {
        let next = DeferredChrome {
            policy,
            options,
            presentation,
        };
        if let Some(chrome) = self.deferred.as_mut().and_then(Arc::get_mut) {
            *chrome = next;
        } else {
            self.deferred = Some(Arc::new(next));
        }
    }

    /// The resolved panel used for minimap hits in this plan.
    #[must_use]
    pub fn minimap_panel_rect(&self) -> Option<ViewRect> {
        self.geometry.minimap
    }

    pub(crate) fn offscreen_indicators(&self) -> &[super::OffscreenIndicatorItem] {
        &self.geometry.indicators
    }

    /// After native publication only painted slots may receive input, even
    /// during an input-only rebuild before the next native frame arrives.
    pub fn indicator_bounds(&self, item: &super::OffscreenIndicatorItem) -> Option<ViewRect> {
        if self.native_indicators && self.hits.indicator_override(item.representative).is_none() {
            return None;
        }
        self.hits.indicator_rect(item)
    }
    pub(crate) fn part_hit_rect(&self, part: CanvasPart) -> Option<ViewRect> {
        match part {
            CanvasPart::EdgeLabel { edge, slot } => self.hits.bounds(edge, slot),
            CanvasPart::Host(id) => self.hits.host_part_rect(id),
            CanvasPart::OffscreenIndicator { representative } => self
                .geometry
                .indicators
                .iter()
                .find(|i| i.representative == representative)
                .and_then(|i| self.indicator_bounds(i)),
            CanvasPart::NodeAdornment { node, slot } => self.hits.adornment_rect(node, slot),
            _ => None,
        }
    }

    /// Parent-end handles are keyed by child identity. The shared trunk has no handle.
    pub(crate) fn live_node_overrides(
        &self,
        document: crate::DocumentKey,
    ) -> Option<&LiveNodeRects> {
        (self.geometry.document == document).then_some(&self.geometry.node_overrides)
    }

    fn matches_source<S: GraphSource + ?Sized>(&self, source: &S) -> bool {
        self.geometry.document == source.document_key()
            && self.geometry.source_revision == source.revisions()
    }

    /// Replace a label's measured screen bounds. Invalid bounds restore radius picking.
    pub fn register_edge_label_bounds(&mut self, edge: EdgeId, bounds: ViewRect) {
        // The original standalone API also accepts synthetic host edges.
        Arc::make_mut(&mut self.hits).push_label(edge, 0, Some(bounds));
    }

    pub(crate) fn has_label_slot(&self, edge: EdgeId, index: usize) -> bool {
        self.geometry.label_slots.contains(&(edge, index))
    }

    pub fn register_edge_label_bounds_at(&mut self, edge: EdgeId, index: usize, bounds: ViewRect) {
        if !self.has_label_slot(edge, index) {
            return;
        }
        Arc::make_mut(&mut self.hits).push_label(edge, index, Some(bounds));
    }

    pub fn suppress_edge_label_hit(&mut self, edge: EdgeId) {
        self.suppress_edge_label_hit_at(edge, 0);
    }

    pub fn suppress_edge_label_hit_at(&mut self, edge: EdgeId, index: usize) {
        Arc::make_mut(&mut self.hits).push_label(edge, index, None);
    }

    #[must_use]
    pub fn edge_label_bounds(&self, edge: EdgeId) -> Option<ViewRect> {
        self.edge_label_bounds_at(edge, 0)
    }

    #[must_use]
    pub fn edge_label_bounds_at(&self, edge: EdgeId, index: usize) -> Option<ViewRect> {
        self.hits.bounds(edge, index)
    }

    #[must_use]
    pub fn all_edge_label_bounds(&self) -> &[(EdgeId, ViewRect)] {
        &self.hits.entries
    }

    pub(crate) fn same_frame(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.geometry, &other.geometry)
    }

    /// Adds or replaces an overlay's hit rectangle. Supply the owner card and its screen rectangle
    /// to carry hover through the gap between the card and the overlay.
    pub fn register_overlay(
        &mut self,
        id: OverlayId,
        bounds: ViewRect,
        owner: Option<(NodeId, ViewRect)>,
    ) {
        self.register_overlay_with_owner(id, bounds, OverlayOwner::from(owner));
    }

    /// Adds or replaces an overlay owned by an authored edge, keeping `hovered_edge` and
    /// `hovered_edge_midpoint` anchored while the pointer moves onto the overlay.
    pub fn register_edge_overlay(&mut self, id: OverlayId, bounds: ViewRect, edge: EdgeId) {
        self.register_overlay_with_owner(id, bounds, OverlayOwner::Edge(edge));
    }

    /// Adds or replaces an overlay's hit rectangle with an explicit [`OverlayOwner`].
    pub fn register_overlay_with_owner(
        &mut self,
        id: OverlayId,
        bounds: ViewRect,
        owner: OverlayOwner,
    ) {
        self.overlays.register(id, bounds, owner);
    }

    /// Picks the topmost interactive target using the frame's screen-space chrome and live geometry.
    #[must_use]
    pub fn pick<S: GraphSource + ?Sized>(
        &self,
        view: &CanvasView,
        source: &S,
        point: ViewPoint,
    ) -> HitTarget {
        self.pick_detail(view, source, point).target
    }

    #[must_use]
    pub fn pick_detail<S: GraphSource + ?Sized>(
        &self,
        view: &CanvasView,
        source: &S,
        point: ViewPoint,
    ) -> HitDetail {
        self.pick_with_minimap(view, source, point, true, &mut Default::default())
    }

    pub(crate) fn set_brackets(&mut self, view: &mut CanvasView, plan: &super::EdgePaintPlan) {
        let brackets = &mut Arc::get_mut(&mut self.geometry)
            .expect("exclusive frame geometry")
            .brackets;
        brackets.clear();
        brackets.extend(plan.summary_brackets.iter().filter_map(|item| {
            let path = view.flattened_bracket(item.summary_node, plan.bracket_path(item)?)?;
            Some((item.summary_node, path))
        }));
    }

    fn detail(&self, part: CanvasPart, bounds: Option<ViewRect>) -> HitDetail {
        HitDetail {
            target: part.target(),
            part,
            bounds,
            frame_rev: self.frame_rev,
        }
    }

    fn host_detail(&self, point: ViewPoint, layer: CanvasPaintLayer) -> Option<HitDetail> {
        let (id, rect) = self.hits.pick_host(point, layer)?;
        Some(self.detail(CanvasPart::Host(id), Some(rect)))
    }

    fn node_detail(&self, view: &CanvasView, node: NodeId) -> HitDetail {
        let geometry = &self.geometry;
        let bounds = geometry
            .node_overrides
            .get(&node)
            .copied()
            .unwrap_or_else(|| view.visible_node_geometry(node).map(|(_, _, rect)| rect))
            .and_then(|rect| {
                project_rect(
                    geometry.viewport,
                    view.active_bounds(node, Some(&geometry.hulls), rect),
                )
            });
        self.detail(CanvasPart::Node(node), bounds)
    }

    pub(crate) fn pick_with_minimap<S: GraphSource + ?Sized>(
        &self,
        view: &CanvasView,
        source: &S,
        point: ViewPoint,
        include_minimap: bool,
        scratch: &mut ChromeScratch,
    ) -> HitDetail {
        let geometry = &self.geometry;
        if view.viewport() != geometry.viewport
            || view.scene_rev() != geometry.scene_rev
            || !self.matches_source(source)
            || !point.is_finite()
        {
            return self.detail(CanvasPart::Canvas, None);
        }
        if let Some(chrome) = self.pick_chrome(view, source, point, include_minimap, scratch) {
            return chrome;
        }
        if let Some(canvas) = point.to_canvas_point(geometry.viewport)
            && let Some(edge) = view.pick_live_view_edge(
                source,
                canvas,
                geometry.edge_radius,
                Some(&geometry.edge_overrides),
                Some(&geometry.structural),
            )
        {
            // A direct press on the parent end of an unselected branch can
            // start a reconnect too. Keep the same clipping and span rules.
            if let crate::ViewEdgeId::Structural(child) = edge
                && !view.selection().structural_branches.contains(&child)
                && geometry.options.show_reconnect_knobs
                && geometry.lod != NodeLod::Overview
                && source
                    .node(child)
                    .is_some_and(|n| view.can_drag_node(&source.policy(), &n))
                && let Some(route) = geometry
                    .structural
                    .get(&child)
                    .map_or_else(|| view.structural_route(child), Option::as_ref)
                && let Some(start) = HandleClip::new(
                    geometry.options.viewport_size,
                    &self.occluders,
                    geometry.minimap,
                )
                .branch_handle(
                    geometry.viewport,
                    route,
                    geometry.handle_radius,
                    std::iter::empty(),
                )
                && start.distance_to(point) <= geometry.handle_radius
            {
                return self.detail(
                    CanvasPart::BranchReconnectKnob(child),
                    Some(circle_bounds(start, geometry.handle_radius)),
                );
            }
            return self.detail(CanvasPart::Edge(edge), None);
        }
        if !self.geometry.brackets.is_empty()
            && let Some(canvas) = point.to_canvas_point(geometry.viewport)
        {
            let radius = geometry.edge_radius / geometry.viewport.zoom;
            for (node, path) in self.geometry.brackets.iter().rev() {
                if let Ok(Some(distance)) = crate::flattened_edge_distance(path, canvas)
                    && distance <= radius
                {
                    let bounds = path
                        .conservative_bounds
                        .and_then(|rect| project_rect(geometry.viewport, rect));
                    return self.detail(CanvasPart::SummaryBracket(*node), bounds);
                }
            }
        }
        if let Some(host) = self.host_detail(point, CanvasPaintLayer::AboveBackdrop) {
            return host;
        }
        if let Some(node) = view.pick_live_node(
            point,
            geometry.min_node_hit_size_px,
            &geometry.node_overrides,
            &geometry.dragging_nodes,
            &geometry.hulls,
            Some(false),
        ) {
            return self.node_detail(view, node);
        }
        self.host_detail(point, CanvasPaintLayer::BehindBackdrop)
            .unwrap_or_else(|| self.detail(CanvasPart::Canvas, None))
    }

    pub(crate) fn chrome_mut(&mut self) -> &mut FrameChrome {
        &mut Arc::get_mut(&mut self.geometry)
            .expect("exclusive frame geometry")
            .chrome
    }
    pub(crate) fn resize_band_rects(&self) -> impl Iterator<Item = ViewRect> + '_ {
        self.geometry.resize_bands.iter().map(|(_, r)| *r)
    }
    pub(crate) fn overlay_at(&self, point: ViewPoint) -> Option<(OverlayId, ViewRect)> {
        self.overlays
            .iter()
            .chain(self.hits.overlays.iter())
            .rev()
            .find(|overlay| overlay.bounds.contains_point(point))
            .map(|overlay| (overlay.id, overlay.bounds))
    }

    fn pick_chrome<S: GraphSource + ?Sized>(
        &self,
        view: &CanvasView,
        source: &S,
        point: ViewPoint,
        include_minimap: bool,
        scratch: &mut ChromeScratch,
    ) -> Option<HitDetail> {
        let geometry = &self.geometry;
        if let Some(&rect) = self
            .occluders
            .iter()
            .find(|rect| rect.contains_point(point))
        {
            return Some(self.detail(CanvasPart::Occluder, Some(rect)));
        }
        if let Some((id, bounds)) = self.overlay_at(point) {
            return Some(self.detail(CanvasPart::Overlay(id), Some(bounds)));
        }
        if include_minimap
            && geometry
                .minimap
                .is_some_and(|rect| rect.contains_point(point))
        {
            return Some(self.detail(CanvasPart::MiniMap, geometry.minimap));
        }
        for item in geometry.indicators.iter().rev() {
            let representative = item.representative;
            if let Some(bounds) = self.indicator_bounds(item)
                && bounds.contains_point(point)
            {
                return Some(self.detail(
                    CanvasPart::OffscreenIndicator { representative },
                    Some(bounds),
                ));
            }
        }
        let deferred = self.deferred.as_ref().map(|chrome| {
            self.resolve_chrome(view, source, point, chrome, scratch);
            &scratch.layout
        });
        let (resize, group_resize, bends, reconnect, labels) = if let Some(plan) = &deferred {
            (
                &plan.resize_handles,
                &plan.group_resize_handles,
                &plan.bend_handles,
                &plan.reconnect_knobs,
                &plan.edge_labels,
            )
        } else {
            (
                &geometry.resize,
                &geometry.group_resize,
                &geometry.bends,
                &geometry.reconnect,
                &geometry.labels,
            )
        };
        let radius = geometry.handle_radius;
        if let Some(handle) = closest(&geometry.connects, point, |handle| {
            (handle.screen_pos, handle.hit_radius_px)
        }) {
            return Some(self.detail(
                CanvasPart::NodeConnectHandle {
                    node: handle.node,
                    side: handle.side,
                },
                Some(circle_bounds(handle.screen_pos, handle.hit_radius_px)),
            ));
        }
        if let Some(knob) = closest(reconnect, point, |knob| (knob.screen_pos, radius)) {
            return Some(self.detail(
                CanvasPart::EdgeReconnectKnob {
                    edge: knob.edge,
                    end: knob.endpoint,
                },
                Some(circle_bounds(knob.screen_pos, radius)),
            ));
        }
        if let Some(&(child, _)) =
            closest(&geometry.branch_handles, point, |(_, pos)| (*pos, radius))
        {
            return Some(self.detail(CanvasPart::BranchReconnectKnob(child), None));
        }
        if let Some(handle) = closest(bends, point, |handle| (handle.screen_pos, radius)) {
            return Some(self.detail(
                CanvasPart::EdgeBendHandle {
                    edge: handle.edge,
                    waypoint: 0,
                },
                Some(circle_bounds(handle.screen_pos, radius)),
            ));
        }
        if let Some(handle) = closest(group_resize, point, |handle| (handle.screen_pos, radius)) {
            return Some(self.detail(
                CanvasPart::GroupResizeHandle(handle.handle),
                Some(circle_bounds(handle.screen_pos, radius)),
            ));
        }
        if let Some(handle) = closest(resize, point, |handle| (handle.screen_pos, radius)) {
            return Some(self.detail(
                CanvasPart::NodeResizeHandle {
                    node: handle.node,
                    handle: handle.handle,
                },
                Some(circle_bounds(handle.screen_pos, radius)),
            ));
        }
        if !self.hide_drop_badges
            && let Some((node, side, rect)) = geometry.drop_badge
            && rect.contains_point(point)
        {
            return Some(self.detail(CanvasPart::DropBadge { node, side }, Some(rect)));
        }
        if let Some(host) = self.host_detail(point, CanvasPaintLayer::AboveForeground) {
            return Some(host);
        }
        if let Some(((edge, slot), rect)) = self.hits.pick_label(point) {
            return Some(self.detail(CanvasPart::EdgeLabel { edge, slot }, Some(rect)));
        }
        if let Some(port) = view.nearest_compatible_port(
            source,
            point,
            geometry.port_radius,
            Some(&geometry.node_overrides),
            |p| self.shows_ports(view, p.node),
        ) {
            let node = source.port(port)?.node;
            return Some(self.detail(CanvasPart::Port { node, port }, None));
        }
        let bands = deferred
            .as_ref()
            .map_or(&geometry.resize_bands, |p| &p.resize_bands);
        if let Some(&(part, bounds)) = bands
            .iter()
            .rev()
            .find(|(_, band)| band.contains_point(point))
        {
            return Some(self.detail(part, Some(bounds)));
        }
        if let Some((&(node, slot), &(rect, _))) = self
            .hits
            .adornments
            .iter()
            .filter(|(_, (rect, _))| rect.contains_point(point))
            .max_by_key(|(_, (_, order))| *order)
        {
            return Some(self.detail(CanvasPart::NodeAdornment { node, slot }, Some(rect)));
        }
        if let Some(node) = view.pick_live_node(
            point,
            geometry.min_node_hit_size_px,
            &geometry.node_overrides,
            &geometry.dragging_nodes,
            &geometry.hulls,
            Some(true),
        ) {
            return Some(self.node_detail(view, node));
        }
        let unmeasured = labels.iter().filter(|label| {
            (label.screen_pos.x - point.x).abs() <= radius
                && (label.screen_pos.y - point.y).abs() <= radius
                && !self
                    .hits
                    .index
                    .contains_key(&(label.edge, label.label_index))
                && !self
                    .hits
                    .suppressed
                    .contains(&(label.edge, label.label_index))
        });
        closest(unmeasured, point, |label| (label.screen_pos, radius)).map(|label| {
            self.detail(
                CanvasPart::Edge(crate::ViewEdgeId::Authored(label.edge)),
                None,
            )
        })
    }

    fn resolve_chrome<S: GraphSource + ?Sized>(
        &self,
        view: &CanvasView,
        source: &S,
        point: ViewPoint,
        chrome: &DeferredChrome,
        scratch: &mut ChromeScratch,
    ) {
        let geometry = &self.geometry;
        let options = chrome.options;
        let plan = &mut scratch.layout;
        plan.viewport = geometry.viewport;
        plan.viewport_size = options.viewport_size;
        plan.lod = geometry.lod;
        plan.overview_mode = geometry.lod == NodeLod::Overview;
        plan.group_resize_bounds = None;
        plan.group_resize_handles.clear();
        plan.resize_handles.clear();
        plan.resize_bands.clear();
        plan.bend_handles.clear();
        plan.reconnect_knobs.clear();
        plan.edge_labels.clear();
        plan.visible_edges.clear();
        let radius = geometry.handle_radius.max(5.0);
        let query = circle_bounds(point, radius);
        super::chrome::fill_group_resize_chrome(
            view,
            source,
            &chrome.presentation,
            &chrome.policy,
            options,
            plan,
        );
        if plan.group_resize_bounds.is_none()
            && options.show_resize_handles
            && !chrome.policy.is_read_only()
            && !view.selection().nodes.is_empty()
        {
            let ids = &mut scratch.nodes;
            view.visible_nodes_into(query, 0., ids);
            ids.retain(|id| !geometry.node_overrides.contains_key(id));
            ids.extend(geometry.node_overrides.keys().copied());
            view.sort_nodes_for_paint(ids);
            for &node in ids.iter() {
                if !view.selection().nodes.contains(&node)
                    || options.item_lod(
                        view,
                        node,
                        geometry.lod,
                        true,
                        geometry.node_size(view, node),
                    ) != NodeLod::Full
                    || view.is_container_collapsed(node)
                {
                    continue;
                }
                if let Some(rect) = view
                    .effective_node_rect(node, &chrome.presentation)
                    .and_then(|rect| project_rect(geometry.viewport, rect))
                    && rect.intersects(query)
                    && shows_resize_handles(rect, options)
                    && source
                        .node(node)
                        .is_some_and(|facts| view.can_resize_node(&chrome.policy, &facts))
                {
                    push_resize_handles(
                        &mut plan.resize_handles,
                        &mut plan.resize_bands,
                        node,
                        rect,
                        source.node(node).is_some_and(|n| n.is_container),
                        false,
                        options,
                    );
                }
            }
        }
        let edge_radius = radius + positive_px(options.reconnect_knob_inset_px);
        if let Some(bounds) = circle_bounds(point, edge_radius).to_canvas_rect(geometry.viewport) {
            view.indexed_edge_ids_into(bounds, &mut plan.visible_edges);
            plan.visible_edges
                .retain(|edge| !geometry.edge_overrides.contains_key(edge));
            plan.visible_edges
                .extend(
                    geometry
                        .edge_overrides
                        .ready
                        .iter()
                        .filter_map(|(&edge, live)| {
                            live.as_ref()
                                .filter(|live| live.bounds.intersects(bounds))
                                .map(|_| edge)
                        }),
                );
            plan.visible_edges.sort_unstable();
            view.fill_edge_chrome(
                source,
                &chrome.presentation,
                &chrome.policy,
                options,
                plan,
                geometry.handle_radius,
                false,
                Some(&geometry.edge_overrides),
                &[],
            );
        }
        HandleClip::new(options.viewport_size, &self.occluders, geometry.minimap).cull(
            plan,
            geometry.handle_radius,
            &mut scratch.bands,
        );
    }

    /// Identifies the owning card for a hit or a hover bridge. Hover bridges keep the card's
    /// chrome mounted without turning the gap into a clickable card.
    #[must_use]
    pub fn hover_owner<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        point: ViewPoint,
        hit: HitTarget,
    ) -> Option<NodeId> {
        if !self.matches_source(source) {
            return None;
        }
        if !viewport_rect(self.geometry.options.viewport_size).contains_point(point)
            || self.occluders.iter().any(|r| r.contains_point(point))
        {
            return None;
        }
        if !matches!(hit, HitTarget::Overlay(_))
            && self
                .geometry
                .minimap
                .is_some_and(|r| r.contains_point(point))
        {
            return None;
        }
        let bridged_card = || {
            self.overlays
                .iter()
                .chain(self.hits.overlays.iter())
                .rev()
                .find_map(|overlay| {
                    overlay
                        .bridge
                        .filter(|&bridge| bridge.contains(point))
                        .and_then(|_| overlay.owner.node())
                })
                .or_else(|| {
                    self.geometry
                        .connect_bridges
                        .iter()
                        .find_map(|bridge| bridge.owner(point))
                })
        };
        match hit {
            HitTarget::MiniMap | HitTarget::Occluder | HitTarget::OffscreenIndicator(_) => None,
            HitTarget::Overlay(id) => self
                .overlays
                .iter()
                .chain(self.hits.overlays.iter())
                .rev()
                .find(|overlay| overlay.id == id && overlay.bounds.contains_point(point))
                .and_then(|overlay| overlay.owner.node()),
            HitTarget::Node(node)
                if source
                    .node(node)
                    .is_some_and(|facts| facts.is_container || facts.z_index < 0) =>
            {
                bridged_card().or(Some(node))
            }
            HitTarget::Node(node)
            | HitTarget::SummaryBracket(node)
            | HitTarget::NodeAdornment(node, _)
            | HitTarget::Resize(node, _)
            | HitTarget::Connect(node, _)
            | HitTarget::DropBadge(node, _) => Some(node),
            HitTarget::Port(port) => source.port(port).map(|port| port.node),
            HitTarget::StructuralBranch(_)
            | HitTarget::Edge(_)
            | HitTarget::EdgeLabel(..)
            | HitTarget::Background => bridged_card(),
            HitTarget::Bend(_) | HitTarget::Reconnect(_, _) | HitTarget::GroupResize(_) => None,
        }
    }

    /// Identifies the owning authored edge for an edge-owned overlay hit.
    #[must_use]
    pub fn hover_edge_owner<S: GraphSource + ?Sized>(
        &self,
        view: &CanvasView,
        source: &S,
        point: ViewPoint,
        hit: HitTarget,
    ) -> Option<EdgeId> {
        if !self.matches_source(source) {
            return None;
        }
        if !viewport_rect(self.geometry.options.viewport_size).contains_point(point)
            || self.occluders.iter().any(|r| r.contains_point(point))
        {
            return None;
        }
        match hit {
            HitTarget::Overlay(id) => self
                .overlays
                .iter()
                .chain(self.hits.overlays.iter())
                .rev()
                .find(|overlay| overlay.id == id && overlay.bounds.contains_point(point))
                .and_then(|overlay| overlay.owner.edge())
                .filter(|&edge| {
                    source.edge(edge).is_some_and(|e| {
                        !e.hidden && view.resolve_effective_edge_endpoints(&e).is_some()
                    })
                }),
            HitTarget::Background | HitTarget::Edge(_) => {
                let (edge, midpoint) = self.geometry.edge_midpoint?;
                if self
                    .geometry
                    .minimap
                    .is_some_and(|r| r.contains_point(point))
                    || matches!(hit, HitTarget::Edge(id) if id != edge)
                {
                    return None;
                }
                self.overlays
                    .iter()
                    .chain(self.hits.overlays.iter())
                    .rev()
                    .find_map(|overlay| {
                        let center = overlay.bounds.center()?;
                        (overlay.owner.edge() == Some(edge)
                            && center.distance_to(midpoint)
                                <= super::placement::edge_action_limit(overlay.bounds.size)
                            && HoverBridge::Segment(midpoint, center).contains(point))
                        .then_some(edge)
                    })
            }
            _ => None,
        }
    }
}

fn opposite_handle_side(side: HandlePosition) -> HandlePosition {
    match side {
        HandlePosition::Top => HandlePosition::Bottom,
        HandlePosition::Right => HandlePosition::Left,
        HandlePosition::Bottom => HandlePosition::Top,
        HandlePosition::Left => HandlePosition::Right,
    }
}

fn effective_connect_handle_sides<S: GraphSource + ?Sized>(
    view: &CanvasView,
    source: &S,
    facts: &crate::NodeFacts<'_>,
    profile: &CanvasProfile,
    nodes: &LiveNodeRects,
    branches: &crate::view::LiveStructuralRoutes,
) -> crate::SideMask {
    let base = facts
        .connect_handle_sides
        .unwrap_or(profile.connection.node_connect_handle_sides);
    match profile.connection.node_connect_handle_role_policy {
        crate::NodeConnectHandleRolePolicy::AllNodes => base,
        crate::NodeConnectHandleRolePolicy::FreeNodesOnly => {
            if facts.branch_parent.is_some() || view.has_branch_children(facts.id) {
                crate::SideMask::NONE
            } else {
                base
            }
        }
        crate::NodeConnectHandleRolePolicy::AvoidBranchAxes => {
            let rect = |id| {
                nodes
                    .get(&id)
                    .copied()
                    .unwrap_or_else(|| view.node_rect(source, id))
            };
            let sides = |parent, child| {
                if let Some(route) = branches
                    .get(&child)
                    .map_or_else(|| view.structural_route(child), Option::as_ref)
                {
                    return (
                        route.endpoints.source.position,
                        route.endpoints.target.position,
                    );
                }
                let orientation = view.orientation_for(parent, profile.drop.orientation);
                let wing = view.child_wing(parent, Some(child), Some(nodes));
                orientation.connector_sides(wing).unwrap_or_else(|| {
                    let facing = |a, b| rect(a)?.facing_side(rect(b)?.center()?);
                    (
                        facing(parent, child).unwrap_or(HandlePosition::Right),
                        facing(child, parent).unwrap_or(HandlePosition::Left),
                    )
                })
            };
            let mut mask = base;
            if let Some(parent) = facts.branch_parent {
                let incoming = sides(parent, facts.id).1;
                mask = mask
                    .with(incoming, false)
                    .with(opposite_handle_side(incoming), false);
            }
            if view.has_branch_children(facts.id)
                && view.orientation_for(facts.id, profile.drop.orientation)
                    == crate::BranchLayoutMode::Bilateral
            {
                mask = mask
                    .with(HandlePosition::Left, false)
                    .with(HandlePosition::Right, false);
            }
            for &child in view.branch_children(Some(facts.id)) {
                mask = mask.with(sides(facts.id, child).0, false);
            }
            mask
        }
    }
}

fn card_connect_handle_positions(
    card: ViewRect,
    mask: crate::SideMask,
    offset: f32,
) -> impl Iterator<Item = (HandlePosition, ViewPoint)> {
    let ViewPoint { x, y } = card.origin;
    let ViewSize { width, height } = card.size;
    let (mx, my) = (x + width * 0.5, y + height * 0.5);
    [
        (HandlePosition::Top, ViewPoint::new(mx, y - offset)),
        (
            HandlePosition::Right,
            ViewPoint::new(x + width + offset, my),
        ),
        (
            HandlePosition::Bottom,
            ViewPoint::new(mx, y + height + offset),
        ),
        (HandlePosition::Left, ViewPoint::new(x - offset, my)),
    ]
    .into_iter()
    .filter(move |(side, p)| mask.contains(*side) && p.is_finite())
}

fn pick_nearest_side_in_proximity(
    card: ViewRect,
    candidates: impl Iterator<Item = (HandlePosition, ViewPoint)>,
    pointer: ViewPoint,
    offset: f32,
    hit_radius: f32,
) -> Option<(HandlePosition, ViewPoint)> {
    if !pointer.is_finite() {
        return None;
    }
    let halo = offset + hit_radius + 48.0;
    let proximity = ViewRect::new(
        ViewPoint::new(card.origin.x - halo, card.origin.y - halo),
        ViewSize::new(card.size.width + halo * 2.0, card.size.height + halo * 2.0),
    );
    if !proximity.contains_point(pointer) {
        return None;
    }
    let score = |(side, center): &(HandlePosition, ViewPoint)| {
        let distance = center.distance_to(pointer);
        let primary = if card.contains_point(pointer) {
            match side {
                HandlePosition::Left => pointer.x - card.left(),
                HandlePosition::Right => card.right() - pointer.x,
                HandlePosition::Top => pointer.y - card.top(),
                HandlePosition::Bottom => card.bottom() - pointer.y,
            }
        } else {
            distance
        };
        (primary, distance)
    };
    candidates.min_by(|a, b| {
        let a = score(a);
        let b = score(b);
        a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1))
    })
}

#[derive(Clone, Copy)]
pub(crate) struct HandleClip<'a> {
    view: ViewRect,
    pub(super) occluders: &'a [ViewRect],
    pub(super) minimap: Option<ViewRect>,
}
impl<'a> HandleClip<'a> {
    pub(crate) fn new(
        size: ViewSize,
        occluders: &'a [ViewRect],
        minimap: Option<ViewRect>,
    ) -> Self {
        Self {
            view: viewport_rect(size),
            occluders,
            minimap,
        }
    }
    fn branch_handle(
        self,
        viewport: ViewportTransform,
        route: &crate::CachedStructuralRoute,
        radius: f32,
        occupied: impl Iterator<Item = ViewPoint> + Clone,
    ) -> Option<ViewPoint> {
        let segments = &route.flattened.segments;
        let start = viewport.screen_point_for_canvas(segments.first()?.from)?;
        let end = viewport.screen_point_for_canvas(route.endpoints.target.point)?;
        let knob = if route.trunk_segment.is_some() {
            super::chrome::separated_knob(segments, viewport, radius, occupied)?
        } else {
            start
        };
        ((route.trunk_segment.is_some() || start.distance_to(end) >= 28.)
            && self.visible(knob, radius))
        .then_some(knob)
    }

    fn visible(self, center: ViewPoint, radius: f32) -> bool {
        let bounds = circle_bounds(center, radius);
        self.view.contains_point(center)
            && !self
                .occluders
                .iter()
                .chain(&self.minimap)
                .any(|r| r.contains_point(center) || r.intersects(bounds))
    }
    fn cull(self, layout: &mut RenderLayoutPlan, radius: f32, scratch: &mut BandScratch) {
        layout
            .resize_handles
            .retain(|h| self.visible(h.screen_pos, radius));
        layout
            .group_resize_handles
            .retain(|h| self.visible(h.screen_pos, radius));
        layout
            .bend_handles
            .retain(|h| self.visible(h.screen_pos, radius));
        layout
            .reconnect_knobs
            .retain(|h| self.visible(h.screen_pos, radius));
        if layout
            .hovered_edge_midpoint
            .is_some_and(|(_, p)| !self.visible(p, 0.))
        {
            layout.hovered_edge_midpoint = None;
            layout.hovered_edge_tangent = None;
        }
        if layout.resize_bands.is_empty() || (self.occluders.is_empty() && self.minimap.is_none()) {
            return;
        }
        scratch.panels.clear();
        scratch.panels.extend_from_slice(self.occluders);
        scratch.panels.extend(self.minimap);
        scratch.bands.clear();
        for &(part, band) in &layout.resize_bands {
            crate::subtract_disjoint_rects_into(
                band,
                &scratch.panels,
                &mut scratch.next,
                &mut scratch.pieces,
            );
            scratch
                .bands
                .extend(scratch.pieces.iter().map(|&r| (part, r)));
        }
        std::mem::swap(&mut scratch.bands, &mut layout.resize_bands);
        scratch.bands.clear();
    }
}
#[derive(Debug, Clone, Default, PartialEq)]
struct BandScratch {
    panels: Vec<ViewRect>,
    next: Vec<ViewRect>,
    pieces: Vec<ViewRect>,
    bands: Vec<(CanvasPart, ViewRect)>,
}

pub(crate) fn nearest_connect_handle_side<S: GraphSource + ?Sized>(
    view: &CanvasView,
    source: &S,
    profile: &CanvasProfile,
    plan: &HitPlan,
    node: NodeId,
    pointer: ViewPoint,
) -> Option<HandlePosition> {
    let g = &plan.geometry;
    let connection = &profile.connection;
    if !connection.show_node_connect_handles
        || source.policy().is_read_only()
        || g.lod == NodeLod::Overview
        || !plan.shows_ports(view, node)
    {
        return None;
    }
    let facts = source.node(node).filter(|facts| facts.z_index >= 0)?;
    // The live overrides contain the effective rects for the published presentation.
    let rect =
        g.node_overrides.get(&node).copied().unwrap_or_else(|| {
            view.effective_node_rect(node, &InteractionPresentation::default())
        })?;
    let card = project_rect(view.viewport, rect)?;
    let mask = effective_connect_handle_sides(
        view,
        source,
        &facts,
        profile,
        &g.node_overrides,
        &g.structural,
    );
    let (_, hit_radius, offset, retreat) = connect_handle_metrics(connection, card)?;
    if !retreat
        && connection.node_connect_handle_visibility
            != crate::NodeConnectHandleVisibility::NearestSideOnHover
    {
        return None;
    }
    let clip = HandleClip::new(g.options.viewport_size, &plan.occluders, g.minimap);
    let candidates = card_connect_handle_positions(card, mask, offset)
        .filter(|(_, p)| clip.visible(*p, hit_radius));
    pick_nearest_side_in_proximity(card, candidates, pointer, offset, hit_radius)
        .map(|(side, _)| side)
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct ConnectHandles {
    card: ViewRect,
    candidates: [Option<NodeConnectHandleItem>; 4],
    nearest: Option<HandlePosition>,
}

impl ConnectHandles {
    pub(crate) fn visible(&self) -> impl Iterator<Item = &NodeConnectHandleItem> {
        self.candidates
            .iter()
            .flatten()
            .filter(|h| self.nearest.is_none_or(|side| side == h.side))
    }
}

pub(crate) fn connect_handles<S: GraphSource + ?Sized>(
    view: &CanvasView,
    source: &S,
    live: &crate::view::LiveGeometry,
    profile: &CanvasProfile,
    layout: &RenderLayoutPlan,
    presentation: &InteractionPresentation,
    clip: HandleClip<'_>,
) -> ConnectHandles {
    let connection = &profile.connection;
    if !connection.show_node_connect_handles
        || source.policy().is_read_only()
        || layout.lod == NodeLod::Overview
        || presentation.has_active_gesture()
    {
        return ConnectHandles::default();
    }
    let selected = &view.selection().nodes;
    let single_selected = selected.first().copied().filter(|_| selected.len() == 1);
    let view_rect = viewport_rect(layout.viewport_size);
    let foreground_rect = |node| {
        let facts = source.node(node).filter(|facts| facts.z_index >= 0)?;
        let effective = view.effective_node_rect(node, presentation)?;
        if profile.scene.layout_options(layout.viewport_size).item_lod(
            view,
            node,
            layout.lod,
            selected.contains(&node),
            Some(effective.size),
        ) == NodeLod::Overview
        {
            return None;
        }
        let rect = project_rect(layout.viewport, effective)?;
        rect.intersects(view_rect).then_some((node, facts, rect))
    };
    let target = match connection.node_connect_handle_visibility {
        crate::NodeConnectHandleVisibility::SelectedOnly => {
            single_selected.and_then(foreground_rect)
        }
        crate::NodeConnectHandleVisibility::HoveredOrSelected
        | crate::NodeConnectHandleVisibility::NearestSideOnHover => presentation
            .hovered_node
            .and_then(foreground_rect)
            .or_else(|| single_selected.and_then(foreground_rect)),
    };
    let Some((node, facts, card)) = target else {
        return ConnectHandles::default();
    };
    let mask = effective_connect_handle_sides(
        view,
        source,
        &facts,
        profile,
        &live.nodes,
        &live.structural,
    );
    let Some((radius, hit_radius, offset, retreat)) = connect_handle_metrics(connection, card)
    else {
        return ConnectHandles::default();
    };
    let candidates = card_connect_handle_positions(card, mask, offset)
        .filter(|(_, p)| clip.visible(*p, hit_radius));
    let mut resolved = ConnectHandles {
        card,
        ..Default::default()
    };
    for (slot, (side, screen_pos)) in resolved.candidates.iter_mut().zip(candidates) {
        *slot = Some(NodeConnectHandleItem {
            node,
            side,
            screen_pos,
            radius_px: radius,
            hit_radius_px: hit_radius,
            hover_progress: 0.,
        });
    }
    if retreat
        || connection.node_connect_handle_visibility
            == crate::NodeConnectHandleVisibility::NearestSideOnHover
    {
        let positions = resolved
            .candidates
            .iter()
            .flatten()
            .map(|h| (h.side, h.screen_pos));
        let Some((side, _)) = presentation
            .pointer_view_pos
            .and_then(|p| pick_nearest_side_in_proximity(card, positions, p, offset, hit_radius))
        else {
            return ConnectHandles::default();
        };
        resolved.nearest = Some(side);
    }
    resolved
}

fn positive_px(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn connect_handle_metrics(
    connection: &crate::ConnectionPolicy,
    card: ViewRect,
) -> Option<(f32, f32, f32, bool)> {
    let extent = card.size.width.min(card.size.height);
    let min = positive_px(connection.min_connect_handle_extent_px);
    if extent < min {
        return None;
    }
    let threshold = positive_px(connection.small_card_retreat_extent_px);
    let radius = positive_px(connection.node_connect_handle_radius_px);
    let hit_radius = positive_px(connection.node_connect_handle_hit_radius_px).max(radius);
    let offset = positive_px(connection.node_connect_handle_offset_px).max(hit_radius + 1.0);
    let t = if threshold > min {
        ((extent - min) / (threshold - min)).clamp(0., 1.)
    } else {
        1.
    };
    let offset = hit_radius + 1. + (offset - hit_radius - 1.) * t * t * (3. - 2. * t);
    Some((radius, hit_radius, offset, extent < threshold))
}

pub(super) fn active_connect_handle(
    view: &CanvasView,
    profile: &CanvasProfile,
    layout: &RenderLayoutPlan,
    clip: HandleClip<'_>,
    presentation: &InteractionPresentation,
) -> Option<NodeConnectHandleItem> {
    let connection = &profile.connection;
    let wire = presentation.connection_preview.as_ref()?;
    if !connection.show_node_connect_handles
        || wire.reconnecting_edge.is_some()
        || wire.from.anchor.port_id().is_some()
    {
        return None;
    }
    let viewport = layout.viewport;
    let rect = view.effective_node_rect(wire.from.node, presentation)?;
    if layout.lod == NodeLod::Overview
        || profile.scene.layout_options(layout.viewport_size).item_lod(
            view,
            wire.from.node,
            layout.lod,
            view.selection().nodes.contains(&wire.from.node),
            Some(rect.size),
        ) == NodeLod::Overview
    {
        return None;
    }
    let anchor = wire.from_position?;
    let side = anchor.position;
    let mut screen_pos = viewport.screen_point_for_canvas(anchor.point)?;
    let (radius_px, hit_radius_px, offset, _) =
        connect_handle_metrics(connection, project_rect(viewport, rect)?)?;
    match side {
        HandlePosition::Left => screen_pos.x -= offset,
        HandlePosition::Right => screen_pos.x += offset,
        HandlePosition::Top => screen_pos.y -= offset,
        HandlePosition::Bottom => screen_pos.y += offset,
    }
    clip.visible(screen_pos, hit_radius_px)
        .then_some(NodeConnectHandleItem {
            hover_progress: 1.,
            node: wire.from.node,
            side,
            screen_pos,
            radius_px,
            hit_radius_px,
        })
}

/// Clips painted bounds and expands the original visual box to `min_hit_size` before clipping to `clip`.
/// Completely clipped parts (zero visible ink inside `clip`) return empty visual and hit rectangles.
#[must_use]
pub fn clip_hit_rect(
    visible: ViewRect,
    clip: ViewRect,
    min_hit_size: ViewSize,
) -> (ViewRect, ViewRect) {
    let Some(visual) = visible.intersect(clip) else {
        return (ViewRect::default(), ViewRect::default());
    };
    let hit = visible
        .expand_to_min_size(min_hit_size)
        .intersect(clip)
        .unwrap_or(visual);
    (visual, hit)
}

fn closest<'a, T: 'a>(
    items: impl IntoIterator<Item = &'a T, IntoIter: DoubleEndedIterator>,
    point: ViewPoint,
    mut circle: impl FnMut(&T) -> (ViewPoint, f32),
) -> Option<&'a T> {
    items
        .into_iter()
        .rev()
        .filter_map(|item| {
            let (pos, radius) = circle(item);
            let distance = point.distance_to(pos);
            (distance <= radius).then_some((item, distance))
        })
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(item, _)| item)
}

pub(crate) fn project_rect(viewport: ViewportTransform, rect: CanvasRect) -> Option<ViewRect> {
    let origin = viewport.screen_point_for_canvas(rect.origin)?;
    let rect = ViewRect::new(
        origin,
        ViewSize::new(
            rect.size.width * viewport.zoom,
            rect.size.height * viewport.zoom,
        ),
    );
    rect.is_positive_finite().then_some(rect)
}

pub(super) fn circle_bounds(point: ViewPoint, radius: f32) -> ViewRect {
    ViewRect::new(
        ViewPoint::new(point.x - radius, point.y - radius),
        ViewSize::new(radius * 2.0, radius * 2.0),
    )
}

/// The corridor tapers from the whole card side to the handle hit disk.
#[derive(Debug, PartialEq)]
struct ConnectBridge {
    card: ViewRect,
    handle: NodeConnectHandleItem,
}
impl ConnectBridge {
    fn owner(&self, point: ViewPoint) -> Option<NodeId> {
        let card = self.card;
        let h = self.handle;
        let p = h.screen_pos;
        let (along, normal, offset, span) = match h.side {
            HandlePosition::Top => (
                point.x - p.x,
                card.top() - point.y,
                card.top() - p.y,
                card.size.width,
            ),
            HandlePosition::Bottom => (
                point.x - p.x,
                point.y - card.bottom(),
                p.y - card.bottom(),
                card.size.width,
            ),
            HandlePosition::Left => (
                point.y - p.y,
                card.left() - point.x,
                card.left() - p.x,
                card.size.height,
            ),
            HandlePosition::Right => (
                point.y - p.y,
                point.x - card.right(),
                p.x - card.right(),
                card.size.height,
            ),
        };
        let t = ((normal - 3.) / (offset + h.hit_radius_px)).clamp(0., 1.);
        let half_width = (span * 0.5) * (1. - t) + h.hit_radius_px * t + 3.;
        (normal >= -3. && normal <= offset && along.abs() <= half_width).then_some(h.node)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum HoverBridge {
    Strip(ViewRect),
    Segment(ViewPoint, ViewPoint),
}
impl HoverBridge {
    fn contains(self, p: ViewPoint) -> bool {
        match self {
            Self::Strip(r) => r.contains_point(p),
            Self::Segment(a, b) => {
                let (x, y) = (b.x - a.x, b.y - a.y);
                let t = (((p.x - a.x) * x + (p.y - a.y) * y) / (x * x + y * y).max(f32::EPSILON))
                    .clamp(0., 1.);
                p.distance_to(ViewPoint::new(a.x + x * t, a.y + y * t)) <= 4.
            }
        }
    }
}
fn bridge_between(card: ViewRect, chrome: ViewRect) -> HoverBridge {
    let axis = |a: f32, b: f32, c: f32, d: f32| {
        let start = a.max(c);
        let end = b.min(d);
        if start <= end {
            let mid = (start + end) * 0.5;
            (mid, mid, (end - start) * 0.5)
        } else if b < c {
            (b, c, 0.)
        } else {
            (a, d, 0.)
        }
    };
    let (x, u, w) = axis(card.left(), card.right(), chrome.left(), chrome.right());
    let (y, v, h) = axis(card.top(), card.bottom(), chrome.top(), chrome.bottom());
    if x != u && y != v {
        return HoverBridge::Segment(ViewPoint::new(x, y), ViewPoint::new(u, v));
    }
    let w = if (y - v).abs() > 24. { w.min(24.) } else { w };
    let h = if (x - u).abs() > 24. { h.min(24.) } else { h };
    HoverBridge::Strip(ViewRect::new(
        ViewPoint::new(x.min(u) - w - 3., y.min(v) - h - 3.),
        ViewSize::new((x - u).abs() + 2. * w + 6., (y - v).abs() + 2. * h + 6.),
    ))
}

impl HitGeometry {
    fn node_size(&self, view: &CanvasView, id: NodeId) -> Option<crate::CanvasSize> {
        match self.node_overrides.get(&id) {
            Some(rect) => rect.map(|rect| rect.size),
            None => view.visible_node_geometry(id).map(|(_, _, rect)| rect.size),
        }
    }

    fn is_resizing(&self, id: NodeId) -> bool {
        self.resizing_nodes.contains(&id)
    }

    fn adornment_owner(&self, view: &CanvasView, id: NodeId) -> bool {
        view.is_node_effectively_visible(id)
            && !self.is_resizing(id)
            && self.options.item_lod(
                view,
                id,
                self.lod,
                view.selection().nodes.contains(&id),
                self.node_size(view, id),
            ) == NodeLod::Full
    }
}

#[cfg(test)]
mod audit_hits {
    use super::*;
    use crate::{CanvasPoint, CanvasSize, Edge, Graph, GraphStore, Node};
    #[test]
    fn overlay_order_owner_occlusion_and_unchanged_hits() {
        let mut graph: Graph = Graph::new();
        let mut add = |x| {
            graph.add_node(
                Node::new("n", CanvasPoint::new(x, 10.), ())
                    .with_fixed_size(CanvasSize::new(100., 60.)),
            )
        };
        let a = add(0.);
        let b = add(300.);
        let edge = graph.add_edge(Edge::between_nodes(a, b).with_label("test"));
        let source = GraphStore::new(graph);
        let mut engine = crate::CanvasEngine::default();
        let size = ViewSize::new(600., 400.);
        let panel = ViewRect::new(ViewPoint::new(400., 200.), ViewSize::new(150., 100.));
        let p = panel.center().unwrap();
        engine.set_minimap_override(Some(Some(panel)), None);
        let mount = engine.begin_frame(&source, size);
        let mut plan = engine.finish_frame(&source, mount, []).hit_plan;
        let view = engine.view();
        assert_eq!(plan.pick(view, &source, p), HitTarget::MiniMap);
        let id = OverlayId::new(1);
        plan.register_overlay(id, panel, Some((a, panel)));
        plan.register_edge_overlay(OverlayId::new(2), panel, edge);
        let hit = plan.pick(view, &source, p);
        assert_eq!(plan.hover_edge_owner(view, &source, p, hit), Some(edge));
        plan.register_overlay(id, panel, Some((a, panel)));
        let hit = plan.pick(view, &source, p);
        assert_eq!(hit, HitTarget::Overlay(id));
        assert_eq!(plan.hover_owner(&source, p, hit), Some(a));
        assert_eq!(plan.overlay_debug_rects().count(), 2);
        plan.occluders = Arc::from([panel]);
        assert_eq!(plan.hover_owner(&source, p, hit), None);
        plan.register_edge_label_bounds_at(edge, 0, panel);
        plan.register_edge_label_bounds_at(edge, 1, panel);
        assert_eq!(plan.all_edge_label_bounds().len(), 1);
        Arc::make_mut(&mut plan.hits).push_adornment(a, 1, panel);
        let shared = Arc::clone(&plan.hits);
        plan.occluders = Arc::from([ViewRect::new(ViewPoint::new(900., 900.), panel.size)]);
        plan.revalidate_adornments(view);
        assert!(Arc::ptr_eq(&plan.hits, &shared));
    }
    #[test]
    fn clipped_bands_keep_original_strip_order() {
        let size = ViewSize::new(100., 100.);
        let panel = ViewRect::new(ViewPoint::new(20., 20.), ViewSize::new(60., 60.));
        let full = ViewRect::new(ViewPoint::default(), size);
        let mut layout = RenderLayoutPlan::default();
        let mut expected = Vec::new();
        for part in [
            CanvasPart::GroupResizeHandle(crate::ResizeHandle::Left),
            CanvasPart::GroupResizeHandle(crate::ResizeHandle::Right),
        ] {
            layout.resize_bands.push((part, full));
            let mut pieces = Vec::new();
            crate::subtract_disjoint_rects_into(full, &[panel], &mut Vec::new(), &mut pieces);
            expected.extend(pieces.into_iter().map(|r| (part, r)));
        }
        HandleClip::new(size, &[panel], None).cull(&mut layout, 4., &mut BandScratch::default());
        assert_eq!(layout.resize_bands, expected);
    }
}
