//! Semantic drag-and-drop zone arbitration for mindmap reparenting, sibling reordering,
//! container framing, and study-card merging.

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize};
use crate::ids::{EdgeId, NodeId};
use crate::input::ModifiersState;
use crate::model::BranchSide;
use crate::store::GraphSource;
use crate::view::CanvasView;

/// Controls when hovering the center of a target card activates [`DropIntent::MergeInto`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum DropMergeMode {
    /// Hovering the center target of a card directly activates `MergeInto`.
    #[default]
    CenterZone,
    /// Requires holding the `Alt` (`Option`) modifier while hovering the center target;
    /// without `Alt`, the center falls back cleanly to `AsChild` (left/right by pointer half).
    AltOnly,
    /// Never activates `MergeInto` (center falls back to `AsChild`).
    Disabled,
}

/// Configurable geometric thresholds governing [`evaluate_drop_zone`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(default)]
pub struct DropZoneConfig {
    /// Enable merging into the central band of a target card (`DropIntent::MergeInto`).
    pub enable_merge: bool,
    /// Trigger policy for [`DropIntent::MergeInto`] (`CenterZone`, `AltOnly`, or `Disabled`).
    pub merge_mode: DropMergeMode,
    /// Enable attaching as a branch child when hovering the outer left/right edge of a card.
    pub enable_branch_reparent: bool,
    /// Enable sibling insertion lines in card edge bands and between sibling cards.
    pub enable_sibling_reorder: bool,
    /// Enable dropping into enclosing `is_container` backdrop frames.
    pub enable_container_drop: bool,
    /// Enable splicing a single dragged node or external payload directly onto an existing edge.
    pub enable_edge_splice: bool,
    /// Screen-pixel hit radius around visible edges when probing [`DropIntent::SpliceEdge`].
    pub edge_splice_radius_px: f32,
    /// Normalized vertical inset ratio (from top and bottom of card) reserved for sibling insertion.
    pub sibling_band_ratio: f32,
    /// Normalized horizontal outer ratio (left/right edge) reserved for attaching as a branch child.
    pub child_edge_ratio: f32,
    /// Canvas-space horizontal tolerance for sibling cards beside the pointer. Gaps up to twice
    /// this distance are eligible. A nonpositive or non-finite value disables gap probing.
    pub gap_probe_margin: f32,
}

impl Default for DropZoneConfig {
    fn default() -> Self {
        Self {
            enable_merge: true,
            merge_mode: DropMergeMode::CenterZone,
            enable_branch_reparent: true,
            enable_sibling_reorder: true,
            enable_container_drop: true,
            enable_edge_splice: false,
            edge_splice_radius_px: 18.0,
            sibling_band_ratio: 0.24,
            child_edge_ratio: 0.36,
            gap_probe_margin: 48.0,
        }
    }
}

impl DropZoneConfig {
    /// Spatial study / mindmap drop arbitration (branch attach, sibling reorder, merge, containers).
    #[must_use]
    pub fn mindmap() -> Self {
        Self::default()
    }

    /// Shader Graph / Blueprint drop arbitration (drop-on-edge splice + backdrop containers).
    #[must_use]
    pub fn shader_graph() -> Self {
        Self {
            enable_merge: false,
            merge_mode: DropMergeMode::Disabled,
            enable_branch_reparent: false,
            enable_sibling_reorder: false,
            enable_container_drop: true,
            enable_edge_splice: true,
            edge_splice_radius_px: 26.0,
            ..Self::default()
        }
    }

    /// Workflow / pipeline drop arbitration (drop-on-edge splice + containers, no mindmap reparent).
    #[must_use]
    pub fn workflow() -> Self {
        Self {
            enable_merge: false,
            merge_mode: DropMergeMode::Disabled,
            enable_branch_reparent: false,
            enable_sibling_reorder: false,
            enable_container_drop: true,
            enable_edge_splice: true,
            edge_splice_radius_px: 22.0,
            ..Self::default()
        }
    }

    #[must_use]
    pub const fn with_merge(mut self, enabled: bool) -> Self {
        self.enable_merge = enabled;
        if !enabled {
            self.merge_mode = DropMergeMode::Disabled;
        } else if matches!(self.merge_mode, DropMergeMode::Disabled) {
            self.merge_mode = DropMergeMode::CenterZone;
        }
        self
    }

    #[must_use]
    pub const fn with_merge_mode(mut self, mode: DropMergeMode) -> Self {
        self.merge_mode = mode;
        self.enable_merge = !matches!(mode, DropMergeMode::Disabled);
        self
    }

    #[must_use]
    pub const fn with_sibling_band_ratio(mut self, ratio: f32) -> Self {
        self.sibling_band_ratio = ratio;
        self
    }

    #[must_use]
    pub const fn with_child_edge_ratio(mut self, ratio: f32) -> Self {
        self.child_edge_ratio = ratio;
        self
    }

    #[must_use]
    pub const fn with_gap_probe_margin(mut self, margin: f32) -> Self {
        self.gap_probe_margin = margin;
        self
    }

    #[must_use]
    pub const fn with_branch_reparent(mut self, enabled: bool) -> Self {
        self.enable_branch_reparent = enabled;
        self
    }

    #[must_use]
    pub const fn with_sibling_reorder(mut self, enabled: bool) -> Self {
        self.enable_sibling_reorder = enabled;
        self
    }

    #[must_use]
    pub const fn with_container_drop(mut self, enabled: bool) -> Self {
        self.enable_container_drop = enabled;
        self
    }

    #[must_use]
    pub const fn with_edge_splice(mut self, enabled: bool) -> Self {
        self.enable_edge_splice = enabled;
        self
    }

    #[must_use]
    pub const fn with_edge_splice_radius(mut self, radius_px: f32) -> Self {
        self.edge_splice_radius_px = radius_px;
        self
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

/// Live drop preview projected into [`crate::InteractionPresentation`] while dragging cards or
/// external items (such as PDF excerpts from a reader pane).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DropPreview {
    pub intent: DropIntent,
    pub target_node: Option<NodeId>,
    pub target_edge: Option<EdgeId>,
    pub target_rect: Option<CanvasRect>,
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
        }
    }

    #[must_use]
    pub const fn for_edge(intent: DropIntent, target_edge: EdgeId) -> Self {
        Self {
            intent,
            target_node: None,
            target_edge: Some(target_edge),
            target_rect: None,
        }
    }

    #[must_use]
    pub const fn canvas(pos: CanvasPoint) -> Self {
        Self::new(DropIntent::Canvas { pos }, None, None)
    }
}

/// Evaluates the semantic drop intent at `canvas_pos`, ignoring all nodes in `excluded_nodes`
/// (e.g. dragged cards and their branch descendants so a parent can never drop onto itself).
#[must_use]
pub fn evaluate_drop_zone<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    canvas_pos: CanvasPoint,
    excluded_nodes: &FxHashSet<NodeId>,
    config: DropZoneConfig,
) -> DropPreview {
    evaluate_drop_zone_with_modifiers(
        source,
        view,
        canvas_pos,
        excluded_nodes,
        config,
        ModifiersState::default(),
    )
}

/// Evaluates the semantic drop intent at `canvas_pos` with live keyboard `modifiers`
/// (used by [`DropMergeMode::AltOnly`]).
#[must_use]
pub fn evaluate_drop_zone_with_modifiers<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    canvas_pos: CanvasPoint,
    excluded_nodes: &FxHashSet<NodeId>,
    config: DropZoneConfig,
    modifiers: ModifiersState,
) -> DropPreview {
    evaluate_drop_zone_with_exclusions(
        source,
        view,
        canvas_pos,
        excluded_nodes.len(),
        excluded_nodes,
        excluded_nodes,
        config,
        modifiers,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn evaluate_drop_zone_with_exclusions<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    canvas_pos: CanvasPoint,
    dragged_count: usize,
    branch_excluded: &FxHashSet<NodeId>,
    container_excluded: &FxHashSet<NodeId>,
    config: DropZoneConfig,
    modifiers: ModifiersState,
) -> DropPreview {
    if !canvas_pos.is_finite() {
        return DropPreview::canvas(CanvasPoint::default());
    }

    let point = CanvasRect::new(canvas_pos, CanvasSize::default());
    let margin = config.gap_probe_margin;
    let max_gap = 2.0 * margin;
    let expanded = if config.enable_sibling_reorder && margin > 0.0 && max_gap.is_finite() {
        let offset = CanvasPoint::new(margin, max_gap);
        CanvasRect::from_points(canvas_pos - offset, canvas_pos + offset)
    } else {
        None
    };
    let probe = expanded.unwrap_or(point);
    let mut candidates = view.nodes_in_rect(source, probe);

    let mut foreground_hit = None;
    let mut container_hit = None;
    let mut gap_candidates = FxHashMap::<_, FxHashMap<NodeId, CanvasRect>>::default();

    // Sort back-to-front then iterate in reverse (topmost first).
    view.sort_nodes_for_paint(&mut candidates);
    for &id in candidates.iter().rev() {
        let Some(facts) = source.node(id) else {
            continue;
        };
        let Some(rect) = view
            .node_rect(source, id)
            .filter(|rect| rect.is_positive_finite())
        else {
            continue;
        };
        if facts.is_container || facts.z_index < 0 {
            if config.enable_container_drop
                && facts.is_container
                && container_hit.is_none()
                && !container_excluded.contains(&id)
                && rect.contains_point(canvas_pos)
                && container_drop_allowed(source, facts.container, container_excluded)
            {
                container_hit = Some((id, rect));
            }
        } else if foreground_hit.is_none() && !branch_excluded.contains(&id) {
            let parent = facts.branch_parent;
            if rect.contains_point(canvas_pos) {
                foreground_hit = Some((id, rect, parent));
            } else if expanded.is_some() && parent.is_none_or(|id| !branch_excluded.contains(&id)) {
                gap_candidates.entry(parent).or_default().insert(id, rect);
            }
        }
        if foreground_hit.is_some() && (!config.enable_container_drop || container_hit.is_some()) {
            break;
        }
    }

    if let Some((target_id, rect, parent)) = foreground_hit {
        let u = ((canvas_pos.x - rect.origin.x) / rect.size.width).clamp(0.0, 1.0);
        let v = ((canvas_pos.y - rect.origin.y) / rect.size.height).clamp(0.0, 1.0);
        let sib_band = config.sibling_band_ratio.clamp(0.0, 0.45);
        let child_band = config.child_edge_ratio.clamp(0.0, 0.45);
        let siblings = view.branch_children(parent);

        // Top and bottom bands insert above or below the card.
        if config.enable_sibling_reorder
            && (v <= sib_band || v >= 1.0 - sib_band)
            && parent.is_none_or(|id| !branch_excluded.contains(&id))
            && let Some(index) = view.branch_child_index(parent, target_id)
        {
            let (before_node, after_node, line_y) = if v <= sib_band {
                let prev = siblings[..index]
                    .iter()
                    .rev()
                    .copied()
                    .find(|id| !branch_excluded.contains(id));
                (prev, Some(target_id), rect.top() - 4.0)
            } else {
                let next = siblings[index + 1..]
                    .iter()
                    .copied()
                    .find(|id| !branch_excluded.contains(id));
                (Some(target_id), next, rect.bottom() + 4.0)
            };
            return sibling_preview(
                source,
                parent,
                before_node,
                after_node,
                [
                    CanvasPoint::new(rect.left(), line_y),
                    CanvasPoint::new(rect.right(), line_y),
                ],
                (target_id, rect),
            );
        }

        // 2. Left / right outer edge -> AsChild on that side.
        if config.enable_branch_reparent && (u <= child_band || u >= 1.0 - child_band) {
            let side = if u >= 1.0 - child_band {
                BranchSide::Right
            } else {
                BranchSide::Left
            };
            return DropPreview::new(
                DropIntent::AsChild {
                    parent: target_id,
                    side,
                },
                Some(target_id),
                Some(rect),
            );
        }

        // 3. Center zone -> MergeInto (when active under `merge_mode`), else fallback to AsChild.
        let merge_active = config.enable_merge
            && match config.merge_mode {
                DropMergeMode::CenterZone => true,
                DropMergeMode::AltOnly => modifiers.alt,
                DropMergeMode::Disabled => false,
            };
        if merge_active {
            return DropPreview::new(
                DropIntent::MergeInto { target: target_id },
                Some(target_id),
                Some(rect),
            );
        }
        if config.enable_branch_reparent {
            let side = if u >= 0.5 {
                BranchSide::Right
            } else {
                BranchSide::Left
            };
            return DropPreview::new(
                DropIntent::AsChild {
                    parent: target_id,
                    side,
                },
                Some(target_id),
                Some(rect),
            );
        }
    } else {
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
                        .find(|id| !branch_excluded.contains(id))?;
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
            return sibling_preview(
                source,
                parent,
                Some(above),
                Some(below),
                [
                    CanvasPoint::new(f32::midpoint(upper.left(), lower.left()), y),
                    CanvasPoint::new(f32::midpoint(upper.right(), lower.right()), y),
                ],
                (below, lower),
            );
        }
    }

    if config.enable_edge_splice
        && dragged_count <= 1
        && config.edge_splice_radius_px.is_finite()
        && config.edge_splice_radius_px > 0.0
        && let Some(edge_id) = view.pick_edge_excluding(
            source,
            canvas_pos,
            config.edge_splice_radius_px,
            branch_excluded,
        )
    {
        return DropPreview::for_edge(
            DropIntent::SpliceEdge {
                edge: edge_id,
                canvas_pos,
            },
            edge_id,
        );
    }

    if let Some((container_id, rect)) = container_hit {
        return DropPreview::new(
            DropIntent::InsideContainer {
                container: container_id,
            },
            Some(container_id),
            Some(rect),
        );
    }

    DropPreview::canvas(canvas_pos)
}

fn container_drop_allowed<S: GraphSource + ?Sized>(
    source: &S,
    mut ancestor: Option<NodeId>,
    excluded: &FxHashSet<NodeId>,
) -> bool {
    let mut visited = FxHashSet::default();
    while let Some(id) = ancestor {
        if excluded.contains(&id) || !visited.insert(id) {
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
