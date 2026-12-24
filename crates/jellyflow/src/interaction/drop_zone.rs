//! Semantic drag-and-drop zone arbitration for mindmap reparenting, sibling reordering,
//! container framing, and study-card merging.

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize};
use crate::ids::{EdgeId, NodeId};
use crate::input::ModifiersState;
use crate::model::{BranchAxis, BranchLayoutMode, BranchSide};
use crate::store::GraphSource;
use crate::view::{CanvasView, LiveGeometry, LiveNodeRects};

/// Controls when hovering the center of a target card activates [`DropIntent::MergeInto`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum DropMergeMode {
    /// Hovering the center target of a card directly activates `MergeInto`.
    #[default]
    CenterZone,
    /// Requires holding the `Alt` (`Option`) modifier while hovering a target card;
    /// holding `Alt` over any part of the card body immediately activates `MergeInto`, while
    /// releasing `Alt` falls back to normal sibling / child / free-canvas resolution.
    AltOnly,
    /// Never activates `MergeInto` (center falls back to `AsChild`).
    Disabled,
}

/// Where a dragged card can attach to another card as a branch child.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum ChildDropZoneMode {
    Disabled,
    /// Growth-side bands inside the target card.
    BodyEdgeRatio(f32),
    /// Zoom-invariant badges centered along eligible growth edges.
    ExternalSideBadge {
        width_px: f32,
        height_px: f32,
        gap_px: f32,
    },
}

/// Placement of an external side badge near a viewport boundary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum SideBadgeOverflowPolicy {
    Clip,
    #[default]
    ClampInsideSafeArea,
}

/// Controls what dropping onto an edge or its measured label proposes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum EdgeDropMode {
    /// Edge drops are disabled.
    #[default]
    Disabled,
    /// Propose splitting the edge via [`DropIntent::SpliceEdge`].
    Splice,
    /// Attach a card or excerpt to the relation via [`DropIntent::AttachToEdge`].
    Attach,
    /// Attach on a measured label and splice on the wire itself.
    AttachOnLabelSpliceOnWire,
}

/// Rules for resolving semantic drops. Probe distances are in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[non_exhaustive]
pub struct DropPolicy {
    pub orientation: BranchLayoutMode,
    pub hysteresis_px: f32,
    pub enable_detach_zone: bool,
    pub detach_distance_px: f32,
    pub emit_blank_canvas_drop_request: bool,
    pub merge_mode: DropMergeMode,
    pub child_zone: ChildDropZoneMode,
    pub side_badge_overflow: SideBadgeOverflowPolicy,
    pub enable_sibling_reorder: bool,
    pub enable_container_drop: bool,
    pub edge_drop_mode: EdgeDropMode,
    /// Allow external excerpts to attach whenever the edge mode supports it.
    pub external_allow_edge_attach: bool,
    pub edge_splice_radius_px: f32,
    pub single_node_reparent_only: bool,
    pub single_node_merge_only: bool,
    /// Fraction of each end of the sibling axis reserved for insertion.
    pub sibling_band_ratio: f32,
    /// Screen-space tolerance for sibling cards beside the pointer. Gaps up to twice this distance
    /// are eligible. A nonpositive or non-finite value disables gap probing.
    pub gap_probe_margin_px: f32,
    /// Whether external payloads may use `merge_mode`.
    pub external_allow_merge: bool,
    /// Overrides `child_zone` for external payloads when set.
    pub external_child_zone: Option<ChildDropZoneMode>,
}

#[derive(Deserialize)]
#[serde(remote = "DropPolicy", default = "DropPolicy::default")]
struct DropPolicyFields {
    orientation: BranchLayoutMode,
    hysteresis_px: f32,
    enable_detach_zone: bool,
    detach_distance_px: f32,
    emit_blank_canvas_drop_request: bool,
    merge_mode: DropMergeMode,
    child_zone: ChildDropZoneMode,
    side_badge_overflow: SideBadgeOverflowPolicy,
    enable_sibling_reorder: bool,
    enable_container_drop: bool,
    edge_drop_mode: EdgeDropMode,
    external_allow_edge_attach: bool,
    edge_splice_radius_px: f32,
    single_node_reparent_only: bool,
    single_node_merge_only: bool,
    sibling_band_ratio: f32,
    gap_probe_margin_px: f32,
    external_allow_merge: bool,
    external_child_zone: Option<ChildDropZoneMode>,
}

#[derive(Deserialize)]
#[serde(rename = "DropPolicy")]
struct DropPolicyWire {
    #[serde(flatten, with = "DropPolicyFields")]
    policy: DropPolicy,
    enable_edge_splice: Option<bool>,
    preset_splice: Option<bool>,
}

impl<'de> Deserialize<'de> for DropPolicy {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if !deserializer.is_human_readable() {
            return DropPolicyFields::deserialize(deserializer);
        }
        let DropPolicyWire {
            mut policy,
            enable_edge_splice,
            preset_splice,
        } = DropPolicyWire::deserialize(deserializer)?;
        let enabled = enable_edge_splice.unwrap_or(false);
        let preset = preset_splice.unwrap_or(false);
        policy.edge_drop_mode = match policy.edge_drop_mode {
            EdgeDropMode::Splice if preset && !enabled => EdgeDropMode::Disabled,
            EdgeDropMode::Disabled if enabled && !preset => EdgeDropMode::Splice,
            mode => mode,
        };
        Ok(policy)
    }
}

impl Default for DropPolicy {
    fn default() -> Self {
        Self {
            orientation: BranchLayoutMode::Right,
            hysteresis_px: 6.0,
            enable_detach_zone: false,
            detach_distance_px: 96.0,
            emit_blank_canvas_drop_request: false,
            merge_mode: DropMergeMode::CenterZone,
            child_zone: ChildDropZoneMode::BodyEdgeRatio(0.36),
            side_badge_overflow: SideBadgeOverflowPolicy::default(),
            enable_sibling_reorder: true,
            enable_container_drop: true,
            edge_drop_mode: EdgeDropMode::Disabled,
            external_allow_edge_attach: true,
            edge_splice_radius_px: 18.0,
            single_node_reparent_only: false,
            single_node_merge_only: false,
            sibling_band_ratio: 0.24,
            gap_probe_margin_px: 48.0,
            external_allow_merge: true,
            external_child_zone: None,
        }
    }
}

impl DropPolicy {
    /// Whether a node drag can produce an internal drop intent or request.
    #[must_use]
    pub fn allows_internal_drop(&self) -> bool {
        self.enable_detach_zone
            || self.emit_blank_canvas_drop_request
            || !matches!(self.merge_mode, DropMergeMode::Disabled)
            || !matches!(self.child_zone, ChildDropZoneMode::Disabled)
            || self.enable_sibling_reorder
            || self.enable_container_drop
            || !matches!(self.edge_drop_mode, EdgeDropMode::Disabled)
    }

    /// Sets the edge-drop behavior (`Disabled`, `Splice`, `Attach`, or `AttachOnLabelSpliceOnWire`).
    pub fn set_edge_drop_mode(&mut self, mode: EdgeDropMode) {
        self.edge_drop_mode = mode;
    }
}

/// The explicitly dragged nodes or the host's external payload identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DragSubject<'a> {
    Node(NodeId),
    Nodes(&'a [NodeId]),
    External(&'a str),
}

impl DragSubject<'_> {
    fn nodes(&self) -> &[NodeId] {
        match self {
            Self::Node(node) => std::slice::from_ref(node),
            Self::Nodes(nodes) => nodes,
            Self::External(_) => &[],
        }
    }
}

/// Stable host-defined identifier scoped to one pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DropRegionId(pub u64);

/// Higher priority, smaller area and lower ID win, in order.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CustomDropRegion {
    pub id: DropRegionId,
    pub rect: CanvasRect,
    pub priority: i32,
}
impl CustomDropRegion {
    #[must_use]
    pub const fn new(id: DropRegionId, rect: CanvasRect) -> Self {
        Self {
            id,
            rect,
            priority: 0,
        }
    }
    #[must_use]
    pub const fn with_priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }
    fn area(self) -> f64 {
        f64::from(self.rect.size.width) * f64::from(self.rect.size.height)
    }
}

/// Semantic drop target determined by [`evaluate_drop_zone`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DropIntent {
    /// Host-owned placement at the canvas pointer.
    CustomRegion {
        region: DropRegionId,
        anchor: CanvasPoint,
    },
    /// Free canvas placement at `pos`.
    Canvas { pos: CanvasPoint },
    /// Release a branch as an independent root at this canvas point.
    DetachBranch { pos: CanvasPoint },
    /// Place inside a canvas container/frame node.
    InsideContainer { container: NodeId },
    /// Reparent as a mindmap child of `parent` on `side`.
    AsChild { parent: NodeId, side: BranchSide },
    /// Insert as a sibling under `parent` between the named neighbors, with a provisional
    /// `sibling_order` and an indicator segment in canvas coordinates.
    InsertSibling {
        #[serde(default)]
        side: Option<BranchSide>,
        parent: Option<NodeId>,
        before_node: Option<NodeId>,
        after_node: Option<NodeId>,
        sibling_order: i64,
        indicator_start: CanvasPoint,
        indicator_end: CanvasPoint,
    },
    /// Merge dragged card(s) or external excerpt into `target` (host applies domain-specific merge).
    MergeInto { target: NodeId },
    /// Splice a single dragged node or external payload directly onto an existing `edge`
    /// (`A -> B` becomes `A -> Node -> B`).
    SpliceEdge {
        edge: EdgeId,
        canvas_pos: CanvasPoint,
    },
    /// Attach a dragged card or external excerpt to an authored relation without splitting it.
    AttachToEdge {
        edge: EdgeId,
        /// The measured label slot, or `None` for the wire itself.
        label_slot: Option<usize>,
        position: CanvasPoint,
        /// Normalized arc length of the nearest point along the edge.
        #[serde(default = "default_half")]
        progress: f32,
    },
}

const fn default_half() -> f32 {
    0.5
}

impl DropIntent {
    pub(crate) fn is_host_only(self) -> bool {
        matches!(
            self,
            Self::CustomRegion { .. } | Self::MergeInto { .. } | Self::AttachToEdge { .. }
        )
    }
}

/// One external side-badge drop affordance shown beside a hovered target card when
/// [`ChildDropZoneMode::ExternalSideBadge`] is active.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DropSideBadge {
    pub parent: NodeId,
    pub side: BranchSide,
    pub rect: CanvasRect,
    /// `true` when the pointer is currently inside this badge and releasing will commit
    /// [`DropIntent::AsChild`] on `side`; `false` when shown in an armed discovery state.
    pub active: bool,
}

/// Live drop preview projected into [`crate::InteractionPresentation`] while dragging cards or
/// external items (such as PDF excerpts from a reader pane).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DropPreview {
    pub intent: DropIntent,
    pub target_node: Option<NodeId>,
    pub target_edge: Option<EdgeId>,
    pub target_rect: Option<CanvasRect>,
    #[serde(default)]
    pub badge_rect: Option<CanvasRect>,
    /// Available left/right external side-badge drop targets shown while hovering a card or
    /// crossing the gap toward its side badges under [`ChildDropZoneMode::ExternalSideBadge`].
    #[serde(default)]
    pub side_badges: [Option<DropSideBadge>; 2],
}

impl DropPreview {
    pub(crate) fn same_slot(self, other: Self) -> bool {
        use DropIntent::*;
        match (self.intent, other.intent) {
            (
                InsertSibling {
                    parent: a,
                    before_node: b,
                    after_node: c,
                    side: d,
                    ..
                },
                InsertSibling {
                    parent: e,
                    before_node: f,
                    after_node: g,
                    side: h,
                    ..
                },
            ) => (a, b, c, d) == (e, f, g, h),
            (CustomRegion { region: a, .. }, CustomRegion { region: b, .. }) => a == b,
            (Canvas { .. }, Canvas { .. }) | (DetachBranch { .. }, DetachBranch { .. }) => true,
            (SpliceEdge { edge: a, .. }, SpliceEdge { edge: b, .. }) => a == b,
            (
                AttachToEdge {
                    edge: a,
                    label_slot: i,
                    ..
                },
                AttachToEdge {
                    edge: b,
                    label_slot: j,
                    ..
                },
            ) => (a, i) == (b, j),
            (a, b) => a == b,
        }
    }

    #[must_use]
    pub const fn new(
        intent: DropIntent,
        target_node: Option<NodeId>,
        target_rect: Option<CanvasRect>,
    ) -> Self {
        Self {
            intent,
            target_node,
            target_edge: None,
            target_rect,
            badge_rect: None,
            side_badges: [None, None],
        }
    }

    #[must_use]
    pub const fn for_edge(intent: DropIntent, target_edge: EdgeId) -> Self {
        Self {
            intent,
            target_node: None,
            target_edge: Some(target_edge),
            target_rect: None,
            badge_rect: None,
            side_badges: [None, None],
        }
    }

    #[must_use]
    pub const fn canvas(pos: CanvasPoint) -> Self {
        Self::new(DropIntent::Canvas { pos }, None, None)
    }

    #[must_use]
    pub const fn with_side_badges(mut self, side_badges: [Option<DropSideBadge>; 2]) -> Self {
        self.side_badges = side_badges;
        self
    }

    /// Iterates over any populated left/right external side badges on this preview.
    pub fn side_badges_iter(&self) -> impl Iterator<Item = DropSideBadge> + '_ {
        self.side_badges.into_iter().flatten()
    }
}

/// Evaluates a semantic drop with independent branch and container exclusions. The drag subject
/// controls eligibility independently of the size of either exclusion set.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn evaluate_drop_zone<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    canvas_pos: CanvasPoint,
    subject: DragSubject<'_>,
    branch_excluded: &FxHashSet<NodeId>,
    container_excluded: &FxHashSet<NodeId>,
    config: DropPolicy,
    modifiers: ModifiersState,
    viewport_zoom: f32,
) -> DropPreview {
    evaluate_drop_zone_in_viewport(
        source,
        view,
        canvas_pos,
        subject,
        branch_excluded,
        container_excluded,
        config,
        modifiers,
        viewport_zoom,
        None,
    )
}

/// Evaluates a semantic drop with optional safe-area geometry for external badges.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn evaluate_drop_zone_in_viewport<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    canvas_pos: CanvasPoint,
    subject: DragSubject<'_>,
    branch_excluded: &FxHashSet<NodeId>,
    container_excluded: &FxHashSet<NodeId>,
    config: DropPolicy,
    modifiers: ModifiersState,
    viewport_zoom: f32,
    safe_canvas_rect: Option<CanvasRect>,
) -> DropPreview {
    evaluate_drop_with_container(
        source,
        view,
        canvas_pos,
        subject,
        branch_excluded,
        container_excluded,
        config,
        modifiers,
        viewport_zoom,
        safe_canvas_rect,
        None,
        None,
    )
    .0
}

/// Probe measured labels before wires at the real pointer position. Legacy splice-only
/// profiles keep their existing priority below card, badge and sibling targets.
fn probe_relation<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    position: CanvasPoint,
    subject: DragSubject<'_>,
    excluded: &FxHashSet<NodeId>,
    policy: DropPolicy,
    live: Option<&LiveGeometry>,
) -> Option<DropPreview> {
    let mode = policy.edge_drop_mode;
    if matches!(mode, EdgeDropMode::Disabled | EdgeDropMode::Splice) {
        return None;
    }
    let external = matches!(subject, DragSubject::External(_));
    if !external && subject.nodes().is_empty() {
        return None;
    }
    let can_attach = !external || policy.external_allow_edge_attach;
    // Engine drags already exclude every primary. Public callers may supply partial sets.
    let extra: FxHashSet<_> = subject
        .nodes()
        .iter()
        .copied()
        .filter(|id| !excluded.contains(id))
        .collect();
    let eligible = |id| {
        source.edge(id).is_some_and(|edge| {
            super::edge_effectively_visible(view, &edge)
                && [edge.source, edge.target]
                    .into_iter()
                    .all(|node| !excluded.contains(&node) && !extra.contains(&node))
        })
    };
    let progress = |edge| {
        live.and_then(|geometry| geometry.edges.get(&edge))
            .map_or_else(
                || view.project_point_on_edge(source, edge, position),
                |route| route.as_ref()?.flattened.project_point(position),
            )
            .map_or(default_half(), |projection| projection.progress)
    };
    let point = view.viewport().screen_point_for_canvas(position)?;
    let hits = view.drop_label_hits(source);
    if hits.is_some_and(|h| {
        h.pick_host(point, crate::CanvasPaintLayer::AboveForeground)
            .is_some()
    }) {
        return None;
    }
    if can_attach
        && let Some(hits) = hits
        && let Some(((edge, slot), _)) = hits.pick_label_where(point, |id, slot| {
            eligible(id)
                && source
                    .edge(id)
                    .is_some_and(|e| view.drop_label_valid(&e, slot))
        })
    {
        let intent = DropIntent::AttachToEdge {
            edge,
            label_slot: Some(slot),
            position,
            progress: progress(edge),
        };
        return Some(DropPreview::for_edge(intent, edge));
    }

    let splice = mode == EdgeDropMode::AttachOnLabelSpliceOnWire;
    if (splice && !external && subject.nodes().len() != 1) || (!splice && !can_attach) {
        return None;
    }
    let (edge, _) = view.pick_edge_in_canvas(
        source,
        position,
        policy.edge_splice_radius_px,
        live.map(|geometry| &geometry.edges),
        false,
        eligible,
    )?;
    let intent = if splice {
        DropIntent::SpliceEdge {
            edge,
            canvas_pos: position,
        }
    } else {
        DropIntent::AttachToEdge {
            edge,
            label_slot: None,
            position,
            progress: progress(edge),
        }
    };
    Some(DropPreview::for_edge(intent, edge))
}

/// Re-probe the closest point of the previous slot. This validates the old slot against
/// current neighbors, permissions and occlusion, even on release without a pointer move.
#[allow(clippy::too_many_arguments)]
pub(super) fn evaluate_drop_with_container<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    pos: CanvasPoint,
    subject: DragSubject<'_>,
    branches: &FxHashSet<NodeId>,
    containers: &FxHashSet<NodeId>,
    config: DropPolicy,
    modifiers: ModifiersState,
    zoom: f32,
    safe_canvas_rect: Option<CanvasRect>,
    live: Option<&LiveGeometry>,
    held: Option<DropPreview>,
) -> (DropPreview, Option<NodeId>) {
    if let Some(preview) = probe_relation(source, view, pos, subject, branches, config, live) {
        return (preview, None);
    }
    let probe = |p| {
        probe_drop(
            source,
            view,
            p,
            subject,
            branches,
            containers,
            config,
            modifiers,
            zoom,
            safe_canvas_rect,
            live,
            held,
        )
    };
    let current = probe(pos);
    let Some(old) = held else {
        return current;
    };
    let badge_over_container = old.badge_rect.is_some()
        && config.side_badge_overflow == SideBadgeOverflowPolicy::ClampInsideSafeArea
        && safe_canvas_rect.is_some()
        && matches!(current.0.intent, DropIntent::InsideContainer { .. });
    let pad = config.hysteresis_px / zoom;
    if !pad.is_finite()
        || pad <= 0.0
        || old.same_slot(current.0)
        || (config.merge_mode == DropMergeMode::AltOnly
            && modifiers.alt
            && matches!(current.0.intent, DropIntent::MergeInto { .. }))
        || (!badge_over_container
            && current
                .0
                .target_node
                .is_some_and(|id| Some(id) != old.target_node))
    {
        return current;
    }
    let Some(id) = old
        .target_node
        .filter(|&id| view.is_node_effectively_visible(id))
    else {
        return current;
    };
    let Some(mut rect) = live
        .and_then(|l| l.nodes.get(&id))
        .copied()
        .unwrap_or_else(|| view.node_rect(source, id))
    else {
        return current;
    };
    match old.intent {
        DropIntent::InsertSibling {
            after_node,
            indicator_start,
            indicator_end,
            ..
        } => {
            let rotate = indicator_start.x == indicator_end.x;
            rect = oriented_rect(rect, rotate);
            let h = rect.size.height * config.sibling_band_ratio.clamp(0.0, 0.45);
            if !h.is_finite() {
                return current;
            }
            if after_node != Some(id) {
                rect.origin.y = rect.bottom() - h;
            }
            rect.size.height = h;
            rect = oriented_rect(rect, rotate);
        }
        DropIntent::AsChild { side, .. } => {
            if old.badge_rect.is_some() {
                let mode = view.orientation_for(id, config.orientation);
                let overrides = live.map(|geometry| &geometry.nodes);
                let Some(badge) = BadgeGeometry::new(config, subject, zoom, safe_canvas_rect)
                    .and_then(|badge| {
                        badge
                            .slots(id, rect, mode, outward_side(view, id, mode, overrides))
                            .into_iter()
                            .flatten()
                            .find(|badge| badge.side == side)
                    })
                else {
                    return current;
                };
                rect = badge.rect;
            } else {
                let mode = view.orientation_for(id, config.orientation);
                let card = rect;
                let rotate = mode.resolve_axes(None).sibling_axis == BranchAxis::Horizontal;
                let zone = if matches!(subject, DragSubject::External(_)) {
                    config.external_child_zone.unwrap_or(config.child_zone)
                } else {
                    config.child_zone
                };
                let ChildDropZoneMode::BodyEdgeRatio(band) = zone else {
                    return current;
                };
                let width = if rotate || config.merge_mode == DropMergeMode::CenterZone {
                    band.clamp(0.0, 0.45)
                } else {
                    0.5
                };
                rect = oriented_rect(rect, rotate);
                let w = rect.size.width * width;
                if side == BranchSide::Right || mode == BranchLayoutMode::TopDown {
                    rect.origin.x = rect.right() - w;
                }
                rect.size.width = w;
                rect = oriented_rect(rect, rotate);
                // Sibling insertion wins the outer bands, even where a child zone
                // would otherwise extend all the way to the card boundary.
                let parent = source.node(id).and_then(|n| n.branch_parent);
                if config.enable_sibling_reorder
                    && parent
                        .is_none_or(|p| !branches.contains(&p) && !subject.nodes().contains(&p))
                {
                    let axis = view
                        .orientation_for(parent.unwrap_or(id), config.orientation)
                        .resolve_axes(None)
                        .sibling_axis;
                    let horizontal = axis == BranchAxis::Horizontal;
                    let card = oriented_rect(card, horizontal);
                    let inset = card.size.height * config.sibling_band_ratio.clamp(0., 0.45);
                    let mut zone = oriented_rect(rect, horizontal);
                    let bottom = zone.bottom().min(card.bottom() - inset);
                    zone.origin.y = zone.top().max(card.top() + inset);
                    zone.size.height = bottom - zone.top();
                    rect = oriented_rect(zone, horizontal);
                }
            }
        }
        DropIntent::InsideContainer { .. } => {
            rect = view.active_bounds(id, live.map(|geometry| &geometry.hulls), rect);
        }
        DropIntent::MergeInto { .. } => {}
        _ => return current,
    }
    if !rect.is_positive_finite() {
        return current;
    }
    // Re-probe inside the live slot. A held preview may never bypass a policy,
    // modifier, exclusion, visibility or hierarchy change.
    let mut near = CanvasPoint::new(
        pos.x.clamp(rect.left(), rect.right()),
        pos.y.clamp(rect.top(), rect.bottom()),
    );
    if pos.distance_to(near) > pad {
        return current;
    }
    if let Some(center) = rect.center() {
        near = near.lerp(center, 0.0001);
    }
    let candidate = probe(near);
    if old.same_slot(candidate.0) {
        candidate
    } else {
        current
    }
}

#[allow(clippy::too_many_arguments)]
fn probe_drop<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    canvas_pos: CanvasPoint,
    subject: DragSubject<'_>,
    branch_excluded: &FxHashSet<NodeId>,
    container_excluded: &FxHashSet<NodeId>,
    config: DropPolicy,
    modifiers: ModifiersState,
    viewport_zoom: f32,
    safe_canvas_rect: Option<CanvasRect>,
    live: Option<&LiveGeometry>,
    held: Option<DropPreview>,
) -> (DropPreview, Option<NodeId>) {
    if !canvas_pos.is_finite() {
        return (DropPreview::canvas(CanvasPoint::default()), None);
    }

    let external = matches!(subject, DragSubject::External(_));
    let single = external || subject.nodes().len() == 1;
    if !external && subject.nodes().is_empty() {
        return (DropPreview::canvas(canvas_pos), None);
    }
    let zoom = if viewport_zoom.is_finite() && viewport_zoom > 0.0 {
        viewport_zoom
    } else {
        1.0
    };
    let reparent = single || !config.single_node_reparent_only;
    let reorder = reparent && config.enable_sibling_reorder;
    let merge = (single || !config.single_node_merge_only)
        && (!external || config.external_allow_merge)
        && match config.merge_mode {
            DropMergeMode::CenterZone => true,
            DropMergeMode::AltOnly => modifiers.alt,
            DropMergeMode::Disabled => false,
        };
    let child_zone = if !reparent {
        ChildDropZoneMode::Disabled
    } else if external {
        config.external_child_zone.unwrap_or(config.child_zone)
    } else {
        config.child_zone
    };
    let badge = BadgeGeometry::new(config, subject, zoom, safe_canvas_rect);
    let point = CanvasRect::new(canvas_pos, CanvasSize::default());
    let margin = config.gap_probe_margin_px / zoom;
    let max_gap = 2.0 * margin;
    let expanded = if reorder && margin > 0.0 && max_gap.is_finite() {
        let offset = CanvasPoint::new(max_gap, max_gap);
        CanvasRect::from_points(canvas_pos - offset, canvas_pos + offset)
    } else {
        None
    };
    let probe = badge
        .and_then(|badge| badge.probe(canvas_pos))
        .and_then(|badge_probe| expanded.unwrap_or(point).union(badge_probe))
        .unwrap_or_else(|| expanded.unwrap_or(point));
    let overrides = live.map(|geometry| &geometry.nodes);
    let sibling_mode =
        |parent: Option<NodeId>, id| view.orientation_for(parent.unwrap_or(id), config.orientation);
    let wing = |parent: Option<NodeId>, id| {
        parent.and_then(|p| {
            (sibling_mode(parent, id) == BranchLayoutMode::Bilateral)
                .then(|| view.child_wing(p, Some(id), overrides))
                .flatten()
        })
    };
    let horizontal = |parent, id| {
        sibling_mode(parent, id).resolve_axes(None).sibling_axis == BranchAxis::Horizontal
    };
    let outward = |id| {
        outward_side(
            view,
            id,
            view.orientation_for(id, config.orientation),
            overrides,
        )
    };
    let badges = |id, rect| {
        badge.map_or([None, None], |badge| {
            badge.slots(
                id,
                rect,
                view.orientation_for(id, config.orientation),
                outward(id),
            )
        })
    };
    // The supplied layout excludes pointer translation and speculative drag previews.
    let hulls = live.map(|geometry| &geometry.hulls);
    view.drop_probe.with(|scratch| {
        let DropProbeScratch {
            candidates,
            subject_set,
            visited,
            gap_candidates,
            groups,
            gaps,
            sweep,
        } = scratch;
        view.live_nodes_in_rect_into(probe, overrides, hulls, candidates);
        view.sort_nodes_for_paint(candidates);

        let mut foreground_hit = None;
        let mut container_hit = None;
        let mut badge_hit = None;
        let mut armed_hit = None;
        let mut bridge_hit = None;
        gap_candidates.clear();
        let explicit_container = subject
            .nodes()
            .first()
            .and_then(|&node| source.node(node)?.container)
            .filter(|&container| {
                subject.nodes().iter().all(|&node| {
                    source
                        .node(node)
                        .is_some_and(|node| node.container == Some(container))
                })
            });
        subject_set.clear();
        subject_set.extend(subject.nodes().iter().copied());
        let branch_excludes = |id| branch_excluded.contains(&id) || subject_set.contains(&id);

        for &id in candidates.iter().rev() {
            let Some(facts) = source.node(id) else {
                continue;
            };
            let rect = overrides
                .and_then(|nodes| nodes.get(&id))
                .copied()
                .unwrap_or_else(|| view.node_rect(source, id));
            let Some(rect) = rect.filter(|rect| rect.is_positive_finite()) else {
                continue;
            };
            if facts.is_container || facts.z_index < 0 {
                if config.enable_container_drop
                    && facts.is_container
                    && (container_hit.is_none() || explicit_container == Some(id))
                    && !container_excluded.contains(&id)
                    && !subject_set.contains(&id)
                    && view.container_hit_contains(id, rect, hulls, canvas_pos, 0.0)
                    && container_drop_allowed(
                        source,
                        facts.container,
                        container_excluded,
                        subject_set,
                        visited,
                    )
                {
                    container_hit = Some((id, view.active_bounds(id, hulls, rect)));
                }
            } else if !branch_excludes(id) {
                let node_badges = badges(id, rect);
                if armed_hit.is_none()
                    && badge.is_some_and(|badge| badge.safe.is_some())
                    && let Some(old) = held
                    && old.side_badges_iter().any(|old| old.parent == id)
                {
                    armed_hit = node_badges
                        .into_iter()
                        .flatten()
                        .find(|badge| {
                            badge.rect.contains_point(canvas_pos)
                                && old
                                    .side_badges_iter()
                                    .any(|old| old.parent == id && old.side == badge.side)
                        })
                        .map(|badge| (id, rect, badge));
                }
                if foreground_hit.is_some() {
                    continue;
                }
                let parent = facts.branch_parent;
                if rect.contains_point(canvas_pos) {
                    foreground_hit = Some((id, rect, parent));
                } else {
                    if badge_hit.is_none() {
                        badge_hit = node_badges
                            .into_iter()
                            .flatten()
                            .find(|badge| badge.rect.contains_point(canvas_pos))
                            .map(|badge| (id, rect, badge));
                    }
                    if bridge_hit.is_none()
                        && node_badges
                            .into_iter()
                            .flatten()
                            .any(|badge| hits_badge_bridge(rect, badge, canvas_pos))
                    {
                        bridge_hit = Some((id, rect));
                    }
                    if expanded.is_some() && parent.is_none_or(|id| !branch_excludes(id)) {
                        let rotate = horizontal(parent, id);
                        let r = oriented_rect(rect, rotate);
                        let p = oriented_point(canvas_pos, rotate);
                        if p.x >= r.left() - margin && p.x <= r.right() + margin {
                            let next = gap_candidates.len();
                            let slot = *gap_candidates
                                .entry((parent, wing(parent, id), rotate))
                                .or_insert_with(|| {
                                    if groups.len() == next {
                                        groups.push(Default::default())
                                    } else {
                                        groups[next].clear()
                                    }
                                    next
                                });
                            groups[slot].insert(id, r);
                        }
                    }
                }
            }
            if foreground_hit.is_some()
                && (held.is_none_or(|old| old.side_badges == [None, None]) || armed_hit.is_some())
                && (!config.enable_container_drop
                    || container_hit
                        .is_some_and(|(id, _)| explicit_container.is_none_or(|owner| owner == id)))
            {
                break;
            }
        }

        let with_container = |preview| (preview, container_hit.map(|(id, _)| id));
        if let Some((id, rect, _)) = foreground_hit
            && merge
            && config.merge_mode == DropMergeMode::AltOnly
        {
            return with_container(DropPreview::new(
                DropIntent::MergeInto { target: id },
                Some(id),
                Some(rect),
            ));
        }
        if let Some((parent, rect, active)) =
            armed_hit.or(badge_hit.filter(|_| foreground_hit.is_none()))
        {
            let mut slots = badges(parent, rect);
            for badge in slots.iter_mut().flatten() {
                badge.active = badge.side == active.side;
            }
            return with_container(DropPreview {
                badge_rect: Some(active.rect),
                side_badges: slots,
                ..DropPreview::new(
                    DropIntent::AsChild {
                        parent,
                        side: active.side,
                    },
                    Some(parent),
                    Some(rect),
                )
            });
        }
        let mut armed_side_badges = [None, None];
        if let Some((target_id, rect, parent)) = foreground_hit {
            armed_side_badges = badges(target_id, rect);

            let u = ((canvas_pos.x - rect.origin.x) / rect.size.width).clamp(0.0, 1.0);
            let v = ((canvas_pos.y - rect.origin.y) / rect.size.height).clamp(0.0, 1.0);
            let sib_band = config.sibling_band_ratio.clamp(0.0, 0.45);
            let siblings = view.branch_children(parent);

            let rotate = horizontal(parent, target_id);
            let ratio = if rotate { u } else { v };
            let side = wing(parent, target_id);
            let neighbor = |&id: &NodeId| {
                !branch_excludes(id)
                    && view.is_node_effectively_visible(id)
                    && wing(parent, id) == side
            };
            if reorder
                && (ratio <= sib_band || ratio >= 1.0 - sib_band)
                && parent.is_none_or(|p| !branch_excludes(p))
                && let Some(index) = view.branch_child_index(parent, target_id)
            {
                let r = oriented_rect(rect, rotate);
                let (before, after, line) = if ratio <= sib_band {
                    (
                        siblings[..index].iter().rev().copied().find(neighbor),
                        Some(target_id),
                        r.top() - 4.0,
                    )
                } else {
                    (
                        Some(target_id),
                        siblings[index + 1..].iter().copied().find(neighbor),
                        r.bottom() + 4.0,
                    )
                };
                return with_container(
                    sibling_preview(
                        source,
                        parent,
                        before,
                        after,
                        side,
                        [
                            oriented_point(CanvasPoint::new(r.left(), line), rotate),
                            oriented_point(CanvasPoint::new(r.right(), line), rotate),
                        ],
                        (target_id, rect),
                    )
                    .with_side_badges(armed_side_badges),
                );
            }
            if let ChildDropZoneMode::BodyEdgeRatio(band) = child_zone {
                let band = band.clamp(0.0, 0.45);
                let mode = view.orientation_for(target_id, config.orientation);
                let side = if u >= 0.5 {
                    BranchSide::Right
                } else {
                    BranchSide::Left
                };
                let attach = match mode {
                    BranchLayoutMode::TopDown => (v >= 1.0 - band).then_some(BranchSide::Auto),
                    BranchLayoutMode::BottomUp => (v <= band).then_some(BranchSide::Auto),
                    _ if outward(target_id).is_some_and(|wing| wing != side) => None,
                    _ => (!merge || u <= band || u >= 1.0 - band).then_some(side),
                };
                if let Some(side) = attach {
                    return with_container(DropPreview::new(
                        DropIntent::AsChild {
                            parent: target_id,
                            side,
                        },
                        Some(target_id),
                        Some(rect),
                    ));
                }
            }
            if merge {
                return with_container(
                    DropPreview::new(
                        DropIntent::MergeInto { target: target_id },
                        Some(target_id),
                        Some(rect),
                    )
                    .with_side_badges(armed_side_badges),
                );
            }
        } else {
            if let Some((parent, rect)) = bridge_hit {
                armed_side_badges = badges(parent, rect);
            }
            let mut best = None;
            for (&(parent, side, rotate), &index) in gap_candidates.iter() {
                let nearby = &groups[index];
                let pos = oriented_point(canvas_pos, rotate);
                let siblings = view.branch_children(parent);
                let miss = |r: CanvasRect| (r.left() - pos.x).max(pos.x - r.right()).max(0.0);
                gaps.clear();
                for (&above, &upper) in nearby {
                    if upper.bottom() >= pos.y {
                        continue;
                    }
                    let Some(index) = view.branch_child_index(parent, above) else {
                        continue;
                    };
                    let Some(below) = siblings[index + 1..].iter().copied().find(|&id| {
                        !branch_excludes(id)
                            && view.is_node_effectively_visible(id)
                            && wing(parent, id) == side
                    }) else {
                        continue;
                    };
                    let Some(&lower) = nearby.get(&below) else {
                        continue;
                    };
                    let gap = lower.top() - upper.bottom();
                    if lower.top() <= pos.y || gap > max_gap {
                        continue;
                    }
                    let left = f32::midpoint(upper.left(), lower.left());
                    let right = f32::midpoint(upper.right(), lower.right());
                    gaps.push(SiblingGap {
                        above,
                        below,
                        left,
                        right,
                        top: upper.bottom(),
                        bottom: lower.top(),
                    });
                }
                remove_occluded_gaps(gaps, nearby, pos.y, sweep);
                for SiblingGap {
                    above,
                    below,
                    left,
                    right,
                    top,
                    bottom,
                } in gaps.drain(..)
                {
                    let upper = nearby[&above];
                    let lower = nearby[&below];
                    let gap = bottom - top;
                    let score = (miss(upper) + miss(lower), gap, above, below);
                    if best.as_ref().is_none_or(|(best, _)| score < *best) {
                        let mid = f32::midpoint(upper.bottom(), lower.top());
                        let preview = sibling_preview(
                            source,
                            parent,
                            Some(above),
                            Some(below),
                            side,
                            [
                                oriented_point(CanvasPoint::new(left, mid), rotate),
                                oriented_point(CanvasPoint::new(right, mid), rotate),
                            ],
                            (below, oriented_rect(lower, rotate)),
                        );
                        best = Some((score, preview));
                    }
                }
            }
            if let Some((_, preview)) = best {
                return with_container(preview);
            }
        }

        if config.edge_drop_mode == EdgeDropMode::Splice
            && single
            && config.edge_splice_radius_px.is_finite()
            && config.edge_splice_radius_px > 0.0
            && let Some(edge) = view.pick_edge_excluding(
                source,
                canvas_pos,
                config.edge_splice_radius_px,
                branch_excluded,
                subject.nodes(),
                live.map(|geometry| &geometry.edges),
            )
        {
            let intent = DropIntent::SpliceEdge { edge, canvas_pos };
            return with_container(DropPreview::for_edge(intent, edge));
        }

        if foreground_hit.is_none()
            && let Some(region) = view
                .custom_drop_regions
                .iter()
                .filter(|r| r.rect.is_positive_finite() && r.rect.contains_point(canvas_pos))
                .min_by(|a, b| {
                    b.priority
                        .cmp(&a.priority)
                        .then_with(|| a.area().total_cmp(&b.area()))
                        .then_with(|| a.id.cmp(&b.id))
                })
        {
            return (
                DropPreview::new(
                    DropIntent::CustomRegion {
                        region: region.id,
                        anchor: canvas_pos,
                    },
                    None,
                    Some(region.rect),
                )
                .with_side_badges(armed_side_badges),
                None,
            );
        }
        if let Some((container_id, rect)) = container_hit {
            return with_container(
                DropPreview::new(
                    DropIntent::InsideContainer {
                        container: container_id,
                    },
                    Some(container_id),
                    Some(rect),
                )
                .with_side_badges(armed_side_badges),
            );
        }

        (
            DropPreview::canvas(canvas_pos).with_side_badges(armed_side_badges),
            None,
        )
    })
}

#[derive(Clone, Copy)]
struct BadgeGeometry {
    width: f32,
    height: f32,
    gap: f32,
    padding: f32,
    safe: Option<CanvasRect>,
}

impl BadgeGeometry {
    fn new(
        config: DropPolicy,
        subject: DragSubject<'_>,
        zoom: f32,
        safe: Option<CanvasRect>,
    ) -> Option<Self> {
        let external = matches!(subject, DragSubject::External(_));
        if !external && config.single_node_reparent_only && subject.nodes().len() != 1 {
            return None;
        }
        let zone = if external {
            config.external_child_zone.unwrap_or(config.child_zone)
        } else {
            config.child_zone
        };
        let ChildDropZoneMode::ExternalSideBadge {
            width_px,
            height_px,
            gap_px,
        } = zone
        else {
            return None;
        };
        let size = CanvasSize::new(width_px / zoom, height_px / zoom);
        let gap = gap_px / zoom;
        (size.is_positive_finite() && gap.is_finite() && gap >= 0.0).then_some(Self {
            width: size.width,
            height: size.height,
            gap,
            padding: 4.0 / zoom,
            safe: safe.filter(|rect| {
                rect.is_positive_finite()
                    && config.side_badge_overflow == SideBadgeOverflowPolicy::ClampInsideSafeArea
            }),
        })
    }

    fn probe(self, point: CanvasPoint) -> Option<CanvasRect> {
        let extra = if self.safe.is_some() {
            self.width + self.gap + self.padding
        } else {
            0.0
        };
        let spread = CanvasPoint::new(
            self.width + self.gap + extra,
            self.height + self.gap + extra,
        );
        CanvasRect::from_points(point - spread, point + spread)
    }

    fn vertical_rect(self, node: CanvasRect, mode: BranchLayoutMode) -> Option<CanvasRect> {
        let top = match mode {
            BranchLayoutMode::TopDown => node.bottom() + self.gap,
            BranchLayoutMode::BottomUp => node.top() - self.gap - self.height,
            _ => return None,
        };
        Some(CanvasRect::new(
            CanvasPoint::new(node.center()?.x - self.width * 0.5, top),
            CanvasSize::new(self.width, self.height),
        ))
    }

    fn rect_for_side(self, node: CanvasRect, side: BranchSide) -> Option<CanvasRect> {
        let left = match side {
            BranchSide::Left => node.left() - self.gap - self.width,
            BranchSide::Right | BranchSide::Auto => node.right() + self.gap,
        };
        Some(CanvasRect::new(
            CanvasPoint::new(left, node.center()?.y - self.height * 0.5),
            CanvasSize::new(self.width, self.height),
        ))
    }

    fn slots(
        self,
        parent: NodeId,
        node: CanvasRect,
        mode: BranchLayoutMode,
        outward: Option<BranchSide>,
    ) -> [Option<DropSideBadge>; 2] {
        let make = |side, rect| {
            self.clamp(node, rect).map(|rect| DropSideBadge {
                parent,
                side,
                rect,
                active: false,
            })
        };
        if let Some(rect) = self.vertical_rect(node, mode) {
            return [make(BranchSide::Auto, rect), None];
        }
        [BranchSide::Left, BranchSide::Right].map(|side| {
            if outward.is_some_and(|outward| outward != side) {
                return None;
            }
            make(side, self.rect_for_side(node, side)?)
        })
    }

    fn clamp(self, node: CanvasRect, rect: CanvasRect) -> Option<CanvasRect> {
        let Some(safe) = self.safe.filter(|safe| {
            safe.expand(self.width + self.gap)
                .is_some_and(|near| near.intersects(node))
        }) else {
            return rect.is_positive_finite().then_some(rect);
        };
        let inset = safe.inset(self.padding)?;
        let size = CanvasSize::new(
            rect.size.width.min(inset.size.width),
            rect.size.height.min(inset.size.height),
        );
        let origin = CanvasPoint::new(
            rect.left()
                .clamp(inset.left(), (inset.right() - size.width).max(inset.left())),
            rect.top()
                .clamp(inset.top(), (inset.bottom() - size.height).max(inset.top())),
        );
        Some(CanvasRect::new(origin, size))
    }
}

fn outward_side(
    view: &CanvasView,
    id: NodeId,
    mode: BranchLayoutMode,
    overrides: Option<&LiveNodeRects>,
) -> Option<BranchSide> {
    match mode {
        BranchLayoutMode::Bilateral => view.child_wing(id, None, overrides),
        BranchLayoutMode::Left => Some(BranchSide::Left),
        BranchLayoutMode::Right | BranchLayoutMode::IndentOutline => Some(BranchSide::Right),
        BranchLayoutMode::TopDown | BranchLayoutMode::BottomUp | BranchLayoutMode::Radial => None,
    }
}

fn hits_badge_bridge(node: CanvasRect, badge: DropSideBadge, point: CanvasPoint) -> bool {
    let rotate = badge.side == BranchSide::Auto;
    let node = oriented_rect(node, rotate);
    let rect = oriented_rect(badge.rect, rotate);
    let point = oriented_point(point, rotate);
    point.y >= rect.top()
        && point.y <= rect.bottom()
        && ((point.x >= node.right() && point.x <= rect.left())
            || (point.x >= rect.right() && point.x <= node.left()))
}

#[derive(Default, Debug)]
pub(crate) struct DropProbeScratch {
    candidates: Vec<NodeId>,
    subject_set: FxHashSet<NodeId>,
    visited: FxHashSet<NodeId>,
    gap_candidates: FxHashMap<(Option<NodeId>, Option<BranchSide>, bool), usize>,
    groups: Vec<FxHashMap<NodeId, CanvasRect>>,
    gaps: Vec<SiblingGap>,
    sweep: GapSweep,
}
#[derive(Default, Debug)]
struct GapSweep {
    rects: Vec<CanvasRect>,
    rights: Vec<f32>,
    blockers: Vec<(f32, f32)>,
}
#[derive(Debug)]
struct SiblingGap {
    above: NodeId,
    below: NodeId,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

// Every gap straddles the pointer. Sweep by right edge, activating rectangles whose
// left edge precedes it. A Fenwick tree over descending right edges then gives the
// closest blockers above and below the pointer in O(log n) per gap.
fn remove_occluded_gaps(
    gaps: &mut Vec<SiblingGap>,
    nearby: &FxHashMap<NodeId, CanvasRect>,
    y: f32,
    sweep: &mut GapSweep,
) {
    if gaps.len() <= 1 {
        gaps.retain(|g| {
            !nearby.values().any(|r| {
                r.left() < g.right && r.right() > g.left && r.top() < g.bottom && r.bottom() > g.top
            })
        });
        return;
    }
    let GapSweep {
        rects,
        rights,
        blockers,
    } = sweep;
    rects.clear();
    rects.extend(nearby.values().copied());
    rects.sort_unstable_by(|a, b| a.left().total_cmp(&b.left()));
    gaps.sort_unstable_by(|a, b| a.right.total_cmp(&b.right));
    rights.clear();
    rights.extend(rects.iter().map(|r| r.right()));
    rights.sort_unstable_by(|a, b| b.total_cmp(a));
    blockers.clear();
    blockers.resize(rights.len() + 1, (f32::NEG_INFINITY, f32::INFINITY));
    let mut pending = rects.iter().peekable();
    gaps.retain(|gap| {
        while let Some(rect) = pending.next_if(|r| r.left() < gap.right) {
            let mut index = 1 + rights.partition_point(|&x| x > rect.right());
            while index < blockers.len() {
                let (above, below) = &mut blockers[index];
                if rect.top() <= y {
                    *above = above.max(rect.bottom());
                } else {
                    *below = below.min(rect.top());
                }
                index += index & index.wrapping_neg();
            }
        }
        let mut index = rights.partition_point(|&x| x > gap.left);
        while index > 0 {
            let (above, below) = blockers[index];
            if above > gap.top || below < gap.bottom {
                return false;
            }
            index &= index - 1;
        }
        true
    });
}

fn container_drop_allowed<S: GraphSource + ?Sized>(
    source: &S,
    mut ancestor: Option<NodeId>,
    excluded: &FxHashSet<NodeId>,
    subject: &FxHashSet<NodeId>,
    visited: &mut FxHashSet<NodeId>,
) -> bool {
    visited.clear();
    while let Some(id) = ancestor {
        if excluded.contains(&id) || subject.contains(&id) || !visited.insert(id) {
            return false;
        }
        ancestor = source.node(id).and_then(|facts| facts.container);
    }
    true
}

// Transpose horizontal sibling bands into the same coordinates as vertical bands.
fn oriented_point(p: CanvasPoint, rotate: bool) -> CanvasPoint {
    if rotate {
        CanvasPoint::new(p.y, p.x)
    } else {
        p
    }
}
fn oriented_rect(r: CanvasRect, rotate: bool) -> CanvasRect {
    if rotate {
        CanvasRect::new(
            oriented_point(r.origin, true),
            CanvasSize::new(r.size.height, r.size.width),
        )
    } else {
        r
    }
}

fn sibling_preview<S: GraphSource + ?Sized>(
    source: &S,
    parent: Option<NodeId>,
    before_node: Option<NodeId>,
    after_node: Option<NodeId>,
    side: Option<BranchSide>,
    [indicator_start, indicator_end]: [CanvasPoint; 2],
    (target, rect): (NodeId, CanvasRect),
) -> DropPreview {
    DropPreview::new(
        DropIntent::InsertSibling {
            parent,
            side,
            before_node,
            after_node,
            sibling_order: compute_sibling_order(source, before_node, after_node),
            indicator_start,
            indicator_end,
        },
        Some(target),
        Some(rect),
    )
}

fn compute_sibling_order<S: GraphSource + ?Sized>(
    source: &S,
    before: Option<NodeId>,
    after: Option<NodeId>,
) -> i64 {
    let before_ord = before
        .and_then(|id| source.node(id))
        .map(|n| n.sibling_order);
    let after_ord = after
        .and_then(|id| source.node(id))
        .map(|n| n.sibling_order);
    match (before_ord, after_ord) {
        (Some(a), Some(b)) => a.midpoint(b),
        (Some(a), None) => a.saturating_add(10),
        (None, Some(b)) => b.saturating_sub(10),
        (None, None) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_gap_sweep_matches_strict_rectangle_intersection() {
        let nearby: FxHashMap<_, _> = (0..1024)
            .map(|i| {
                (
                    NodeId::from_u64(i),
                    CanvasRect::new(
                        CanvasPoint::new((i % 64) as f32 * 8., (i / 64) as f32 * 10.),
                        CanvasSize::new(5., 5.),
                    ),
                )
            })
            .collect();
        let mut gaps: Vec<_> = (0..1024)
            .map(|i| SiblingGap {
                above: NodeId::from_u64(i),
                below: NodeId::from_u64(i + 1),
                left: i as f32,
                right: i as f32 + 2.,
                top: 75. - (i % 3) as f32,
                bottom: 80. + (i % 2) as f32,
            })
            .collect();
        let expected: Vec<_> = gaps
            .iter()
            .filter(|g| {
                !nearby.values().any(|r| {
                    r.left() < g.right
                        && r.right() > g.left
                        && r.top() < g.bottom
                        && r.bottom() > g.top
                })
            })
            .map(|g| g.above)
            .collect();
        remove_occluded_gaps(&mut gaps, &nearby, 77., &mut Default::default());
        assert_eq!(gaps.iter().map(|g| g.above).collect::<Vec<_>>(), expected);
    }
}

#[test]
fn relation_probe_excludes_all_subjects_with_partial_exclusion_sets() {
    let mut g: crate::Graph = crate::Graph::new();
    let mut node = |x| {
        g.add_node(
            crate::Node::new("card", CanvasPoint::new(x, 100.), ())
                .with_fixed_size(crate::CanvasSize::new(100., 60.)),
        )
    };
    let a = node(100.);
    let b = node(500.);
    let mut ids: Vec<_> = (0..256).map(|_| node(800.)).collect();
    g.add_edge(crate::Edge::between_nodes(a, b));
    let mut view = CanvasView::new();
    view.sync_graph(&g);
    view.refresh_routes(&g);
    let mut policy = DropPolicy::default();
    policy.set_edge_drop_mode(EdgeDropMode::Attach);
    let probe = |ids: &[NodeId]| {
        probe_relation(
            &g,
            &view,
            CanvasPoint::new(350., 130.),
            DragSubject::Nodes(ids),
            &Default::default(),
            policy,
            None,
        )
    };
    assert!(probe(&ids).is_some());
    ids.push(b);
    assert!(probe(&ids).is_none());
}
