use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeSet;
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
    BendHandleItem, EdgeLabelItem, NodeLod, ReconnectKnobItem, RenderLayoutOptions,
    RenderLayoutPlan, ResizeHandleItem, push_resize_handles, shows_resize_handles, viewport_rect,
};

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
}

/// The interactive target at a screen point, including canvas chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum HitTarget {
    /// Persistent host UI owns this point.
    Occluder,
    MiniMap,
    Overlay(OverlayId),
    Resize(NodeId, ResizeHandle),
    Bend(EdgeId),
    Reconnect(EdgeId, EdgeEndpoint),
    Connect(NodeId, HandlePosition),
    DropBadge(NodeId, BranchSide),
    Port(PortId),
    NodeAdornment(NodeId, u32),
    Node(NodeId),
    Edge(EdgeId),
    StructuralBranch(NodeId),
    #[default]
    Background,
}

impl HitTarget {
    /// Check document membership for graph targets. Host overlays are view-local.
    #[must_use]
    pub fn exists_in<S: GraphSource + ?Sized>(&self, source: &S) -> bool {
        match *self {
            Self::Background | Self::Occluder | Self::MiniMap | Self::Overlay(_) => true,
            Self::Node(id)
            | Self::Resize(id, _)
            | Self::Connect(id, _)
            | Self::NodeAdornment(id, _)
            | Self::DropBadge(id, _) => source.node(id).is_some(),
            Self::Port(id) => source
                .port(id)
                .is_some_and(|port| source.node(port.node).is_some()),
            Self::Edge(id) | Self::Bend(id) | Self::Reconnect(id, _) => source.edge(id).is_some(),
            Self::StructuralBranch(child) => source
                .node(child)
                .and_then(|node| node.branch_parent)
                .is_some(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct OverlayHit {
    id: OverlayId,
    bounds: ViewRect,
    owner: Option<NodeId>,
    bridge: Option<ViewRect>,
}

#[derive(Debug, PartialEq)]
struct HitGeometry {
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
    dragging_nodes: BTreeSet<NodeId>,
    edge_overrides: LiveEdgeRoutes,
    structural: crate::view::LiveStructuralRoutes,
    resize: Vec<ResizeHandleItem>,
    bends: Vec<BendHandleItem>,
    reconnect: Vec<ReconnectKnobItem>,
    branch_handles: Vec<(NodeId, ViewPoint)>,
    connects: Vec<NodeConnectHandleItem>,
    labels: Vec<EdgeLabelItem>,
    connect_bridges: Vec<(NodeId, ViewRect)>,
    handle_radius: f32,
    port_radius: f32,
    edge_radius: f32,
    min_node_hit_size_px: Option<f32>,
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

/// Native hit regions collected after the final layout pass.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct FrameHits {
    entries: Vec<(EdgeId, ViewRect)>,
    slots: Vec<usize>,
    index: FxHashMap<LabelKey, (usize, u64)>,
    suppressed: FxHashSet<LabelKey>,
    order: u64,
    adornments: FxHashMap<(NodeId, u32), (ViewRect, u64)>,
}

impl FrameHits {
    /// A missing rectangle explicitly suppresses the anchor fallback.
    pub fn push_label(&mut self, edge: EdgeId, label_index: usize, rect: Option<ViewRect>) {
        let key = (edge, label_index);
        if rect.is_none() {
            self.suppressed.insert(key);
        } else {
            self.suppressed.remove(&key);
        }
        let Some(bounds) = rect.filter(|r| r.is_positive_finite()) else {
            if let Some((slot, _)) = self.index.remove(&key) {
                self.entries.swap_remove(slot);
                self.slots.swap_remove(slot);
                if let Some(&(moved, _)) = self.entries.get(slot) {
                    self.index.get_mut(&(moved, self.slots[slot])).unwrap().0 = slot;
                }
            }
            return;
        };
        self.order += 1;
        if let Some((slot, order)) = self.index.get_mut(&key) {
            self.entries[*slot].1 = bounds;
            *order = self.order;
        } else {
            self.index.insert(key, (self.entries.len(), self.order));
            self.entries.push((edge, bounds));
            self.slots.push(label_index);
        }
    }

    pub fn push_adornment(&mut self, node: NodeId, slot: u32, rect: ViewRect) {
        if rect.is_positive_finite() {
            self.order += 1;
            self.adornments.insert((node, slot), (rect, self.order));
        } else {
            self.adornments.remove(&(node, slot));
        }
    }

    pub(crate) fn validate_owners(&mut self, frame: &super::FramePlan) {
        if !self.index.is_empty() || !self.suppressed.is_empty() {
            let valid: FxHashSet<_> = frame
                .edge_labels
                .iter()
                .map(|item| (item.edge, item.label_index))
                .collect();
            for slot in (0..self.entries.len()).rev() {
                let edge = self.entries[slot].0;
                let index = self.slots[slot];
                if !valid.contains(&(edge, index)) {
                    self.push_label(edge, index, None);
                }
            }
            self.suppressed.retain(|key| valid.contains(key));
        }
        if self.adornments.is_empty() {
            return;
        }
        let eligible: FxHashSet<_> = frame
            .foreground_nodes
            .iter()
            .chain(&frame.backdrop_nodes)
            .filter(|item| item.accepts_canonical_measurement())
            .map(|item| item.id)
            .collect();
        self.adornments
            .retain(|(node, _), _| eligible.contains(node));
    }

    pub(crate) fn adornment_rect(&self, node: NodeId, slot: u32) -> Option<ViewRect> {
        self.adornments.get(&(node, slot)).map(|&(rect, _)| rect)
    }

    pub(crate) fn has_adornment(&self, node: NodeId, slot: u32) -> bool {
        self.adornments.contains_key(&(node, slot))
    }

    fn pick_label(&self, point: ViewPoint) -> Option<EdgeId> {
        self.index
            .iter()
            .filter(|(_, (index, _))| self.entries[*index].1.contains_point(point))
            .max_by_key(|(_, (_, order))| *order)
            .map(|(&(edge, _), _)| edge)
    }

    pub(crate) fn bounds(&self, edge: EdgeId, index: usize) -> Option<ViewRect> {
        let &(slot, _) = self.index.get(&(edge, index))?;
        Some(self.entries[slot].1)
    }
}

/// Hit geometry from a completed canvas frame. Stationary cards and wires reuse the view's
/// spatial indexes. Live geometry masks the corresponding stationary entries.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct HitPlan {
    geometry: Arc<HitGeometry>,
    deferred: Option<Arc<DeferredChrome>>,
    overlays: Vec<OverlayHit>,
    pub(crate) hits: Arc<FrameHits>,
    pub(crate) occluders: Vec<ViewRect>,
}

impl HitPlan {
    pub(crate) fn hulls(&self) -> &crate::view::FrameHulls {
        &self.geometry.hulls
    }

    pub(crate) fn revalidate_adornments(&mut self, view: &CanvasView) {
        if self.hits.adornments.is_empty() {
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
        geometry
            .options
            .item_lod(view, id, geometry.lod, view.selection().nodes.contains(&id))
            != NodeLod::Overview
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn build<S: GraphSource + ?Sized>(
        live: crate::view::LiveGeometry,
        options: RenderLayoutOptions,
        view: &CanvasView,
        source: &S,
        profile: &CanvasProfile,
        layout: &RenderLayoutPlan,
        presentation: &InteractionPresentation,
        handles: &[NodeConnectHandleItem],
        minimap: Option<ViewRect>,
    ) -> Self {
        let branch_handles = view
            .selection()
            .structural_branches
            .iter()
            .copied()
            .filter_map(|child| {
                if layout.lod == NodeLod::Overview
                    || presentation.gesture_active
                    || !source.policy().node_draggable(&source.node(child)?)
                {
                    return None;
                }
                let route = live
                    .structural
                    .get(&child)
                    .map_or_else(|| view.structural_route(child), Option::as_ref)?;
                let start = layout
                    .viewport
                    .screen_point_for_canvas(route.flattened.segments.first()?.from)?;
                Some((child, start))
            })
            .collect();
        let connect_bridges = handles
            .iter()
            .filter_map(|handle| {
                let card = view
                    .effective_node_rect(handle.node, presentation)
                    .and_then(|rect| project_rect(layout.viewport, rect))?;
                let bounds = circle_bounds(handle.screen_pos, handle.hit_radius_px);
                Some((handle.node, bridge_between(card, bounds)))
            })
            .collect();
        let drop_badge = presentation.drop_preview.and_then(|preview| {
            if let DropIntent::AsChild { parent, side } = preview.intent {
                Some((
                    parent,
                    side,
                    project_rect(layout.viewport, preview.badge_rect?)?,
                ))
            } else {
                None
            }
        });
        Self {
            geometry: Arc::new(HitGeometry {
                document: source.document_key(),
                source_revision: source.revisions(),
                scene_rev: view.scene_rev(),
                viewport: layout.viewport,
                lod: layout.lod,
                options,
                minimap,
                drop_badge,
                hulls: live.hulls,
                node_overrides: live.nodes,
                dragging_nodes: presentation.dragging_nodes.clone(),
                edge_overrides: live.edges,
                structural: live.structural,
                resize: layout.resize_handles.clone(),
                bends: layout.bend_handles.clone(),
                reconnect: layout.reconnect_knobs.clone(),
                branch_handles,
                connects: handles.to_vec(),
                labels: layout.edge_labels.clone(),
                connect_bridges,
                handle_radius: positive_px(profile.scene.handle_hit_radius_px),
                port_radius: positive_px(profile.connection.acquire_radius_px),
                edge_radius: positive_px(profile.scene.edge_pick_radius_px),
                min_node_hit_size_px: profile.scene.min_node_hit_size_px,
            }),
            deferred: None,
            overlays: Vec::new(),
            hits: Arc::default(),
            occluders: Vec::new(),
        }
    }

    pub(super) fn with_deferred_chrome(
        mut self,
        policy: GraphPolicy,
        options: RenderLayoutOptions,
        presentation: &InteractionPresentation,
    ) -> Self {
        self.deferred = Some(Arc::new(DeferredChrome {
            policy,
            options,
            presentation: presentation.clone(),
        }));
        self
    }

    /// The resolved panel used for minimap hits in this plan.
    #[must_use]
    pub fn minimap_panel_rect(&self) -> Option<ViewRect> {
        self.geometry.minimap
    }

    pub(super) fn branch_handles(&self) -> &[(NodeId, ViewPoint)] {
        &self.geometry.branch_handles
    }

    /// Parent-end handles are keyed by child identity. The shared trunk has no handle.
    pub(crate) fn branch_parent_handle(
        &self,
        view: &CanvasView,
        child: NodeId,
    ) -> Option<ViewPoint> {
        let route = self
            .geometry
            .structural
            .get(&child)
            .map_or_else(|| view.structural_route(child), Option::as_ref)?;
        let first = route.flattened.segments.first()?;
        self.geometry.viewport.screen_point_for_canvas(first.from)
    }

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
        self.register_edge_label_bounds_at(edge, 0, bounds);
    }

    pub fn register_edge_label_bounds_at(&mut self, edge: EdgeId, index: usize, bounds: ViewRect) {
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
        self.overlays.retain(|overlay| overlay.id != id);
        if bounds.is_positive_finite() {
            self.overlays.push(OverlayHit {
                id,
                bounds,
                owner: owner.map(|(node, _)| node),
                bridge: owner
                    .map(|(_, rect)| rect)
                    .filter(|rect| rect.is_positive_finite())
                    .map(|rect| bridge_between(rect, bounds)),
            });
        }
    }

    /// Picks the topmost interactive target using the frame's screen-space chrome and live geometry.
    #[must_use]
    pub fn pick<S: GraphSource + ?Sized>(
        &self,
        view: &CanvasView,
        source: &S,
        point: ViewPoint,
    ) -> HitTarget {
        self.pick_with_minimap(view, source, point, true)
    }

    pub(crate) fn pick_with_minimap<S: GraphSource + ?Sized>(
        &self,
        view: &CanvasView,
        source: &S,
        point: ViewPoint,
        include_minimap: bool,
    ) -> HitTarget {
        let geometry = &self.geometry;
        if view.viewport() != geometry.viewport
            || view.scene_rev() != geometry.scene_rev
            || !self.matches_source(source)
            || !point.is_finite()
        {
            return HitTarget::Background;
        }
        if let Some(chrome) = self.pick_chrome(view, source, point, include_minimap) {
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
            return match edge {
                crate::ViewEdgeId::Authored(id) => HitTarget::Edge(id),
                crate::ViewEdgeId::Structural(id) => HitTarget::StructuralBranch(id),
            };
        }
        view.pick_live_node(
            point,
            geometry.min_node_hit_size_px,
            &geometry.node_overrides,
            &geometry.dragging_nodes,
            &geometry.hulls,
            Some(false),
        )
        .map_or(HitTarget::Background, HitTarget::Node)
    }

    fn pick_chrome<S: GraphSource + ?Sized>(
        &self,
        view: &CanvasView,
        source: &S,
        point: ViewPoint,
        include_minimap: bool,
    ) -> Option<HitTarget> {
        let geometry = &self.geometry;
        if self.occluders.iter().any(|rect| rect.contains_point(point)) {
            return Some(HitTarget::Occluder);
        }
        if include_minimap
            && geometry
                .minimap
                .is_some_and(|rect| rect.contains_point(point))
        {
            return Some(HitTarget::MiniMap);
        }
        if let Some(overlay) = self
            .overlays
            .iter()
            .rev()
            .find(|overlay| overlay.bounds.contains_point(point))
        {
            return Some(HitTarget::Overlay(overlay.id));
        }
        let deferred = self
            .deferred
            .as_ref()
            .map(|chrome| self.resolve_chrome(view, source, point, chrome));
        let (resize, bends, reconnect, labels) = if let Some(plan) = &deferred {
            (
                &plan.resize_handles,
                &plan.bend_handles,
                &plan.reconnect_knobs,
                &plan.edge_labels,
            )
        } else {
            (
                &geometry.resize,
                &geometry.bends,
                &geometry.reconnect,
                &geometry.labels,
            )
        };
        let radius = geometry.handle_radius;
        if let Some(handle) = closest(resize, point, |handle| (handle.screen_pos, radius)) {
            return Some(HitTarget::Resize(handle.node, handle.handle));
        }
        if let Some(handle) = closest(bends, point, |handle| (handle.screen_pos, radius)) {
            return Some(HitTarget::Bend(handle.edge));
        }
        if let Some(knob) = closest(reconnect, point, |knob| (knob.screen_pos, radius)) {
            return Some(HitTarget::Reconnect(knob.edge, knob.endpoint));
        }
        if let Some(&(child, _)) =
            closest(&geometry.branch_handles, point, |(_, pos)| (*pos, radius))
        {
            return Some(HitTarget::StructuralBranch(child));
        }
        if let Some(handle) = closest(&geometry.connects, point, |handle| {
            (handle.screen_pos, handle.hit_radius_px)
        }) {
            return Some(HitTarget::Connect(handle.node, handle.side));
        }
        if let Some((node, side, rect)) = geometry.drop_badge
            && rect.contains_point(point)
        {
            return Some(HitTarget::DropBadge(node, side));
        }
        if let Some(edge) = self.hits.pick_label(point) {
            return Some(HitTarget::Edge(edge));
        }
        if let Some(&(port, _)) = view
            .live_ports_near(
                source,
                point,
                geometry.port_radius,
                &geometry.node_overrides,
                |p| self.shows_ports(view, p.node),
            )
            .first()
        {
            return Some(HitTarget::Port(port));
        }
        if let Some((&(node, slot), _)) = self
            .hits
            .adornments
            .iter()
            .filter(|(_, (rect, _))| rect.contains_point(point))
            .max_by_key(|(_, (_, order))| *order)
        {
            return Some(HitTarget::NodeAdornment(node, slot));
        }
        if let Some(node) = view.pick_live_node(
            point,
            geometry.min_node_hit_size_px,
            &geometry.node_overrides,
            &geometry.dragging_nodes,
            &geometry.hulls,
            Some(true),
        ) {
            return Some(HitTarget::Node(node));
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
        closest(unmeasured, point, |label| (label.screen_pos, radius))
            .map(|label| HitTarget::Edge(label.edge))
    }

    fn resolve_chrome<S: GraphSource + ?Sized>(
        &self,
        view: &CanvasView,
        source: &S,
        point: ViewPoint,
        chrome: &DeferredChrome,
    ) -> RenderLayoutPlan {
        let geometry = &self.geometry;
        let options = chrome.options;
        let mut plan = RenderLayoutPlan {
            viewport: geometry.viewport,
            viewport_size: options.viewport_size,
            lod: geometry.lod,
            ..RenderLayoutPlan::default()
        };
        let radius = geometry.handle_radius.max(1.0);
        let query = circle_bounds(point, radius);
        if options.show_resize_handles
            && !chrome.policy.is_read_only()
            && !view.selection().nodes.is_empty()
        {
            let mut ids = view.visible_nodes(source, query, 0.0);
            ids.retain(|id| !geometry.node_overrides.contains_key(id));
            ids.extend(geometry.node_overrides.keys().copied());
            view.sort_nodes_for_paint(&mut ids);
            for node in ids {
                if !view.selection().nodes.contains(&node)
                    || options.item_lod(view, node, geometry.lod, true) != NodeLod::Full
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
                        .is_some_and(|facts| chrome.policy.node_resizable(&facts))
                {
                    push_resize_handles(&mut plan.resize_handles, node, rect);
                }
            }
        }
        let edge_radius = radius + positive_px(options.reconnect_knob_inset_px);
        if let Some(bounds) = circle_bounds(point, edge_radius).to_canvas_rect(geometry.viewport) {
            plan.visible_edges = view.indexed_edge_ids(bounds);
            plan.visible_edges
                .retain(|edge| !geometry.edge_overrides.contains_key(edge));
            plan.visible_edges
                .extend(geometry.edge_overrides.iter().filter_map(|(&edge, live)| {
                    live.as_ref()
                        .filter(|live| live.bounds.intersects(bounds))
                        .map(|_| edge)
                }));
            plan.visible_edges.sort_unstable();
            view.fill_edge_chrome(
                source,
                &chrome.presentation,
                &chrome.policy,
                options,
                &mut plan,
                false,
                Some(&geometry.edge_overrides),
            );
        }
        plan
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
        let bridged_card = || {
            self.overlays
                .iter()
                .rev()
                .find_map(|overlay| {
                    overlay
                        .bridge
                        .filter(|&bridge| bridge.contains_point(point))
                        .and(overlay.owner)
                })
                .or_else(|| {
                    self.geometry
                        .connect_bridges
                        .iter()
                        .find_map(|&(node, rect)| rect.contains_point(point).then_some(node))
                })
        };
        match hit {
            HitTarget::MiniMap | HitTarget::Occluder => None,
            HitTarget::Overlay(id) => self
                .overlays
                .iter()
                .find(|overlay| overlay.id == id)
                .and_then(|overlay| overlay.owner),
            HitTarget::Node(node)
                if source
                    .node(node)
                    .is_some_and(|facts| facts.is_container || facts.z_index < 0) =>
            {
                bridged_card().or(Some(node))
            }
            HitTarget::Node(node)
            | HitTarget::NodeAdornment(node, _)
            | HitTarget::Resize(node, _)
            | HitTarget::Connect(node, _)
            | HitTarget::DropBadge(node, _) => Some(node),
            HitTarget::Port(port) => source.port(port).map(|port| port.node),
            HitTarget::StructuralBranch(_) | HitTarget::Edge(_) | HitTarget::Background => {
                bridged_card()
            }
            HitTarget::Bend(_) | HitTarget::Reconnect(_, _) => None,
        }
    }
}

pub(super) fn connect_handles<S: GraphSource + ?Sized>(
    view: &CanvasView,
    source: &S,
    policy: &GraphPolicy,
    profile: &CanvasProfile,
    layout: &RenderLayoutPlan,
    presentation: &InteractionPresentation,
) -> Vec<NodeConnectHandleItem> {
    let connection = &profile.connection;
    if !connection.show_node_connect_handles
        || policy.is_read_only()
        || layout.lod == NodeLod::Overview
        || presentation.has_active_gesture()
    {
        return Vec::new();
    }
    let selected = &view.selection().nodes;
    let single_selected = selected.first().copied().filter(|_| selected.len() == 1);
    let view_rect = viewport_rect(layout.viewport_size);
    let foreground_rect = |node| {
        source.node(node).filter(|facts| facts.z_index >= 0)?;
        let rect = project_rect(
            layout.viewport,
            view.effective_node_rect(node, presentation)?,
        )?;
        rect.intersects(view_rect).then_some((node, rect))
    };
    let Some((node, card)) = presentation
        .hovered_node
        .and_then(foreground_rect)
        .or_else(|| single_selected.and_then(foreground_rect))
    else {
        return Vec::new();
    };
    let radius = positive_px(connection.node_connect_handle_radius_px);
    let hit_radius = positive_px(connection.node_connect_handle_hit_radius_px).max(radius);
    let offset = positive_px(connection.node_connect_handle_offset_px).max(hit_radius + 1.0);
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
    .filter(|(side, screen_pos)| {
        connection.node_connect_handle_sides.contains(*side) && screen_pos.is_finite()
    })
    .map(|(side, screen_pos)| NodeConnectHandleItem {
        node,
        side,
        screen_pos,
        radius_px: radius,
        hit_radius_px: hit_radius,
    })
    .collect()
}

fn positive_px(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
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

fn circle_bounds(point: ViewPoint, radius: f32) -> ViewRect {
    ViewRect::new(
        ViewPoint::new(point.x - radius, point.y - radius),
        ViewSize::new(radius * 2.0, radius * 2.0),
    )
}

fn bridge_between(card: ViewRect, chrome: ViewRect) -> ViewRect {
    let bridge_axis = |a: f32, a_size: f32, b: f32, b_size: f32| {
        let between = a.max(b);
        let before = (a + a_size).min(b + b_size);
        (between.min(before) - 3.0, (between - before).abs() + 6.0)
    };
    let (x, width) = bridge_axis(
        card.origin.x,
        card.size.width,
        chrome.origin.x,
        chrome.size.width,
    );
    let (y, height) = bridge_axis(
        card.origin.y,
        card.size.height,
        chrome.origin.y,
        chrome.size.height,
    );
    ViewRect::new(ViewPoint::new(x, y), ViewSize::new(width, height))
}

impl HitGeometry {
    fn adornment_owner(&self, view: &CanvasView, id: NodeId) -> bool {
        view.is_node_effectively_visible(id)
            && !self.node_overrides.contains_key(&id)
            && self
                .options
                .item_lod(view, id, self.lod, view.selection().nodes.contains(&id))
                == NodeLod::Full
    }
}
