//! Semantic drag-and-drop zone arbitration for mindmap reparenting, sibling reordering,
//! container framing, and study-card merging.

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize};
use crate::ids::{EdgeId, NodeId};
use crate::input::ModifiersState;
use crate::model::BranchSide;
use crate::store::GraphSource;
use crate::view::{CanvasView, LiveGeometry};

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
    /// Left and right edge bands inside the target card.
    BodyEdgeRatio(f32),
    /// Zoom-invariant badges centered alongside the left and right edges.
    ExternalSideBadge {
        width_px: f32,
        height_px: f32,
        gap_px: f32,
    },
}

/// Rules for resolving semantic drops. Probe distances are in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(default)]
pub struct DropPolicy {
    pub merge_mode: DropMergeMode,
    pub child_zone: ChildDropZoneMode,
    pub enable_sibling_reorder: bool,
    pub enable_container_drop: bool,
    pub enable_edge_splice: bool,
    pub edge_splice_radius_px: f32,
    pub single_node_reparent_only: bool,
    pub single_node_merge_only: bool,
    /// Normalized vertical inset ratio (from top and bottom of card) reserved for sibling insertion.
    pub sibling_band_ratio: f32,
    /// Screen-space tolerance for sibling cards beside the pointer. Gaps up to twice this distance
    /// are eligible. A nonpositive or non-finite value disables gap probing.
    pub gap_probe_margin_px: f32,
    /// Whether external payloads may use `merge_mode`.
    pub external_allow_merge: bool,
    /// Overrides `child_zone` for external payloads when set.
    pub external_child_zone: Option<ChildDropZoneMode>,
}

impl Default for DropPolicy {
    fn default() -> Self {
        Self {
            merge_mode: DropMergeMode::CenterZone,
            child_zone: ChildDropZoneMode::BodyEdgeRatio(0.36),
            enable_sibling_reorder: true,
            enable_container_drop: true,
            enable_edge_splice: false,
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

/// Semantic drop target determined by [`evaluate_drop_zone`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DropIntent {
    /// Free canvas placement at `pos`.
    Canvas { pos: CanvasPoint },
    /// Place inside a canvas container/frame node.
    InsideContainer { container: NodeId },
    /// Reparent as a mindmap child of `parent` on `side`.
    AsChild { parent: NodeId, side: BranchSide },
    /// Insert as a sibling under `parent` between the named neighbors, with a provisional
    /// `sibling_order` and an indicator segment in canvas coordinates.
    InsertSibling {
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
        None,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
pub(super) fn evaluate_drop_with_container<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    canvas_pos: CanvasPoint,
    subject: DragSubject<'_>,
    branch_excluded: &FxHashSet<NodeId>,
    container_excluded: &FxHashSet<NodeId>,
    config: DropPolicy,
    modifiers: ModifiersState,
    viewport_zoom: f32,
    live: Option<&LiveGeometry>,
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
    let badge = BadgeGeometry::from_zone(child_zone, zoom);
    let point = CanvasRect::new(canvas_pos, CanvasSize::default());
    let margin = config.gap_probe_margin_px / zoom;
    let max_gap = 2.0 * margin;
    let expanded = if reorder && margin > 0.0 && max_gap.is_finite() {
        let offset = CanvasPoint::new(margin, max_gap);
        CanvasRect::from_points(canvas_pos - offset, canvas_pos + offset)
    } else {
        None
    };
    let probe = badge
        .and_then(|badge| badge.probe(canvas_pos))
        .and_then(|badge_probe| expanded.unwrap_or(point).union(badge_probe))
        .unwrap_or_else(|| expanded.unwrap_or(point));
    let overrides = live.map(|geometry| &geometry.nodes);
    let mut candidates = view.live_nodes_in_rect(probe, overrides);
    view.sort_nodes_for_paint(&mut candidates);

    let mut foreground_hit = None;
    let mut container_hit = None;
    let mut badge_hit = None;
    let mut bridge_hit = None;
    let mut gap_candidates = FxHashMap::<_, FxHashMap<NodeId, CanvasRect>>::default();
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
    let branch_excludes = |id| branch_excluded.contains(&id) || subject.nodes().contains(&id);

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
                && !subject.nodes().contains(&id)
                && rect.contains_point(canvas_pos)
                && container_drop_allowed(
                    source,
                    facts.container,
                    container_excluded,
                    subject.nodes(),
                )
            {
                container_hit = Some((id, rect));
            }
        } else if foreground_hit.is_none() && !branch_excludes(id) {
            let parent = facts.branch_parent;
            if rect.contains_point(canvas_pos) {
                foreground_hit = Some((id, rect, parent));
            } else {
                if badge_hit.is_none() {
                    badge_hit = badge
                        .and_then(|badge| badge.hit(rect, canvas_pos))
                        .map(|(side, badge_rect)| (id, rect, side, badge_rect));
                }
                if bridge_hit.is_none()
                    && badge.is_some_and(|badge| badge.hits_bridge(rect, canvas_pos))
                {
                    bridge_hit = Some((id, rect));
                }
                if expanded.is_some() && parent.is_none_or(|id| !branch_excludes(id)) {
                    gap_candidates.entry(parent).or_default().insert(id, rect);
                }
            }
        }
        if foreground_hit.is_some()
            && (!config.enable_container_drop
                || container_hit
                    .is_some_and(|(id, _)| explicit_container.is_none_or(|owner| owner == id)))
        {
            break;
        }
    }

    let with_container = |preview| (preview, container_hit.map(|(id, _)| id));
    let mut armed_side_badges = [None, None];
    if let Some((target_id, rect, parent)) = foreground_hit {
        // Explicit modifier-gated merge overrides body sub-zones across the whole card.
        if merge && config.merge_mode == DropMergeMode::AltOnly {
            return with_container(DropPreview::new(
                DropIntent::MergeInto { target: target_id },
                Some(target_id),
                Some(rect),
            ));
        }

        let u = ((canvas_pos.x - rect.origin.x) / rect.size.width).clamp(0.0, 1.0);
        let v = ((canvas_pos.y - rect.origin.y) / rect.size.height).clamp(0.0, 1.0);
        let sib_band = config.sibling_band_ratio.clamp(0.0, 0.45);
        let siblings = view.branch_children(parent);

        // Top and bottom bands insert above or below the card.
        if reorder
            && (v <= sib_band || v >= 1.0 - sib_band)
            && parent.is_none_or(|id| !branch_excludes(id))
            && let Some(index) = view.branch_child_index(parent, target_id)
        {
            let (before_node, after_node, line_y) = if v <= sib_band {
                let prev = siblings[..index]
                    .iter()
                    .rev()
                    .copied()
                    .find(|&id| !branch_excludes(id));
                (prev, Some(target_id), rect.top() - 4.0)
            } else {
                let next = siblings[index + 1..]
                    .iter()
                    .copied()
                    .find(|&id| !branch_excludes(id));
                (Some(target_id), next, rect.bottom() + 4.0)
            };
            return with_container(sibling_preview(
                source,
                parent,
                before_node,
                after_node,
                [
                    CanvasPoint::new(rect.left(), line_y),
                    CanvasPoint::new(rect.right(), line_y),
                ],
                (target_id, rect),
            ));
        }

        // 2. Left / right outer edge -> AsChild on that side.
        if let ChildDropZoneMode::BodyEdgeRatio(child_band) = child_zone
            && child_band.is_finite()
            && (u <= child_band.clamp(0.0, 0.45) || u >= 1.0 - child_band.clamp(0.0, 0.45))
        {
            let side = if u >= 0.5 {
                BranchSide::Right
            } else {
                BranchSide::Left
            };
            return with_container(DropPreview::new(
                DropIntent::AsChild {
                    parent: target_id,
                    side,
                },
                Some(target_id),
                Some(rect),
            ));
        }

        // 3. Center zone -> MergeInto (when active under `CenterZone`), else fallback to AsChild.
        if merge {
            return with_container(DropPreview::new(
                DropIntent::MergeInto { target: target_id },
                Some(target_id),
                Some(rect),
            ));
        }
        if matches!(child_zone, ChildDropZoneMode::BodyEdgeRatio(_)) {
            let side = if u >= 0.5 {
                BranchSide::Right
            } else {
                BranchSide::Left
            };
            return with_container(DropPreview::new(
                DropIntent::AsChild {
                    parent: target_id,
                    side,
                },
                Some(target_id),
                Some(rect),
            ));
        }
        if let Some(badge) = badge {
            armed_side_badges = badge.side_badges(target_id, rect, None);
        }
    } else if let Some((parent, rect, side, badge_rect)) = badge_hit {
        return with_container(DropPreview {
            badge_rect: Some(badge_rect),
            side_badges: badge.map_or([None, None], |badge| {
                badge.side_badges(parent, rect, Some(side))
            }),
            ..DropPreview::new(
                DropIntent::AsChild { parent, side },
                Some(parent),
                Some(rect),
            )
        });
    } else {
        if let Some((parent, rect)) = bridge_hit
            && let Some(badge) = badge
        {
            armed_side_badges = badge.side_badges(parent, rect, None);
        }
        let horizontal_miss = |rect: CanvasRect| {
            (rect.left() - canvas_pos.x)
                .max(canvas_pos.x - rect.right())
                .max(0.0)
        };
        let best_gap = gap_candidates
            .iter()
            .flat_map(|(&parent, nearby)| {
                let siblings = view.branch_children(parent);
                nearby.iter().filter_map(move |(&above, &upper)| {
                    if upper.bottom() >= canvas_pos.y {
                        return None;
                    }
                    let index = view.branch_child_index(parent, above)?;
                    let below = siblings[index + 1..]
                        .iter()
                        .copied()
                        .find(|&id| !branch_excludes(id))?;
                    let lower = *nearby.get(&below)?;
                    if lower.top() <= canvas_pos.y || lower.top() - upper.bottom() > max_gap {
                        return None;
                    }
                    let left = f32::midpoint(upper.left(), lower.left());
                    let right = f32::midpoint(upper.right(), lower.right());
                    let blocked = nearby.values().any(|rect| {
                        rect.left() < right
                            && rect.right() > left
                            && rect.top() < lower.top()
                            && rect.bottom() > upper.bottom()
                    });
                    (!blocked).then_some((parent, (above, upper), (below, lower)))
                })
            })
            .min_by(
                |(_, (a, upper_a), (b, lower_a)), (_, (c, upper_b), (d, lower_b))| {
                    (horizontal_miss(*upper_a) + horizontal_miss(*lower_a))
                        .total_cmp(&(horizontal_miss(*upper_b) + horizontal_miss(*lower_b)))
                        .then_with(|| {
                            (lower_a.top() - upper_a.bottom())
                                .total_cmp(&(lower_b.top() - upper_b.bottom()))
                        })
                        .then_with(|| (a, b).cmp(&(c, d)))
                },
            );
        if let Some((parent, (above, upper), (below, lower))) = best_gap {
            let y = f32::midpoint(upper.bottom(), lower.top());
            return with_container(sibling_preview(
                source,
                parent,
                Some(above),
                Some(below),
                [
                    CanvasPoint::new(f32::midpoint(upper.left(), lower.left()), y),
                    CanvasPoint::new(f32::midpoint(upper.right(), lower.right()), y),
                ],
                (below, lower),
            ));
        }
    }

    if config.enable_edge_splice
        && single
        && config.edge_splice_radius_px.is_finite()
        && config.edge_splice_radius_px > 0.0
        && let Some(edge_id) = view.pick_edge_excluding(
            source,
            canvas_pos,
            config.edge_splice_radius_px,
            branch_excluded,
            subject.nodes(),
            live.map(|geometry| &geometry.edges),
        )
    {
        return with_container(DropPreview::for_edge(
            DropIntent::SpliceEdge {
                edge: edge_id,
                canvas_pos,
            },
            edge_id,
        ));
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
}

#[derive(Clone, Copy)]
struct BadgeGeometry {
    width: f32,
    height: f32,
    gap: f32,
}

impl BadgeGeometry {
    fn from_zone(zone: ChildDropZoneMode, zoom: f32) -> Option<Self> {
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
        })
    }

    fn probe(self, point: CanvasPoint) -> Option<CanvasRect> {
        let spread = CanvasPoint::new(self.width + self.gap, self.height * 0.5);
        CanvasRect::from_points(point - spread, point + spread)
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

    fn side_badges(
        self,
        parent: NodeId,
        node: CanvasRect,
        active_side: Option<BranchSide>,
    ) -> [Option<DropSideBadge>; 2] {
        let make = |side| {
            self.rect_for_side(node, side).map(|rect| DropSideBadge {
                parent,
                side,
                rect,
                active: active_side == Some(side),
            })
        };
        [make(BranchSide::Left), make(BranchSide::Right)]
    }

    fn hit(self, node: CanvasRect, point: CanvasPoint) -> Option<(BranchSide, CanvasRect)> {
        let side = if point.x < node.left() {
            BranchSide::Left
        } else if point.x > node.right() {
            BranchSide::Right
        } else {
            return None;
        };
        let bounds = self.rect_for_side(node, side)?;
        bounds.contains_point(point).then_some((side, bounds))
    }

    fn hits_bridge(self, node: CanvasRect, point: CanvasPoint) -> bool {
        let Some(center) = node.center() else {
            return false;
        };
        let half_h = self.height * 0.5;
        if point.y < center.y - half_h || point.y > center.y + half_h {
            return false;
        }
        let in_left = point.x >= node.left() - self.gap && point.x < node.left();
        let in_right = point.x > node.right() && point.x <= node.right() + self.gap;
        in_left || in_right
    }
}

fn container_drop_allowed<S: GraphSource + ?Sized>(
    source: &S,
    mut ancestor: Option<NodeId>,
    excluded: &FxHashSet<NodeId>,
    subject: &[NodeId],
) -> bool {
    let mut visited = FxHashSet::default();
    while let Some(id) = ancestor {
        if excluded.contains(&id) || subject.contains(&id) || !visited.insert(id) {
            return false;
        }
        ancestor = source.node(id).and_then(|facts| facts.container);
    }
    true
}

fn sibling_preview<S: GraphSource + ?Sized>(
    source: &S,
    parent: Option<NodeId>,
    before_node: Option<NodeId>,
    after_node: Option<NodeId>,
    [indicator_start, indicator_end]: [CanvasPoint; 2],
    (target, rect): (NodeId, CanvasRect),
) -> DropPreview {
    DropPreview::new(
        DropIntent::InsertSibling {
            parent,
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
