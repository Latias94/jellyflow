use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{CanvasPoint, CanvasRect, CanvasSize, GraphChange, GraphSource, NodeId};
use serde::{Deserialize, Serialize};

use crate::containers::padded_bounds;
use crate::projection::{checked_f32, resolved_rect};

/// Edge or center alignment target for [`align_nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeAlignment {
    Left,
    HorizontalCenter,
    Right,
    Top,
    VerticalCenter,
    Bottom,
}

/// Distribution axis for [`distribute_nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistributeAxis {
    Horizontal,
    Vertical,
}

/// Asymmetric padding around contained nodes when computing a group/comment frame rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GroupPadding {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Default for GroupPadding {
    fn default() -> Self {
        Self {
            top: 44.0,
            right: 24.0,
            bottom: 24.0,
            left: 24.0,
        }
    }
}

impl GroupPadding {
    #[must_use]
    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        self.top.is_finite()
            && self.top >= 0.0
            && self.right.is_finite()
            && self.right >= 0.0
            && self.bottom.is_finite()
            && self.bottom >= 0.0
            && self.left.is_finite()
            && self.left >= 0.0
    }
}

#[derive(Debug, Clone, Copy)]
struct ResolvedNodeBox {
    id: NodeId,
    pos: CanvasPoint,
    origin: (f32, f32),
    rect: CanvasRect,
}

fn resolve_boxes<S: GraphSource + ?Sized>(
    source: &S,
    nodes: impl IntoIterator<Item = NodeId>,
    node_sizes: &BTreeMap<NodeId, CanvasSize>,
    default_size: CanvasSize,
) -> Vec<ResolvedNodeBox> {
    let fallback = if default_size.is_positive_finite() {
        default_size
    } else {
        CanvasSize::new(220.0, 120.0)
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for id in nodes {
        if !seen.insert(id) {
            continue;
        }
        let Some(facts) = source.node(id) else {
            continue;
        };
        if facts.hidden || !facts.pos.is_finite() {
            continue;
        }
        if let Ok((rect, origin)) = resolved_rect(&facts, node_sizes, fallback) {
            out.push(ResolvedNodeBox {
                id,
                pos: facts.pos,
                origin,
                rect,
            });
        }
    }
    out
}

/// Aligns two or more nodes along `alignment`, returning an origin-preserving
/// [`GraphChange::MoveNodes`] edit (or `None` if fewer than 2 nodes or already aligned).
#[must_use]
pub fn align_nodes<S: GraphSource + ?Sized>(
    source: &S,
    nodes: impl IntoIterator<Item = NodeId>,
    alignment: NodeAlignment,
    node_sizes: &BTreeMap<NodeId, CanvasSize>,
    default_size: CanvasSize,
) -> Option<GraphChange> {
    let boxes = resolve_boxes(source, nodes, node_sizes, default_size);
    if boxes.len() < 2 {
        return None;
    }

    let min_x = boxes
        .iter()
        .map(|b| b.rect.origin.x)
        .fold(f32::INFINITY, f32::min);
    let max_x = boxes
        .iter()
        .map(|b| b.rect.origin.x + b.rect.size.width)
        .fold(f32::NEG_INFINITY, f32::max);
    let min_y = boxes
        .iter()
        .map(|b| b.rect.origin.y)
        .fold(f32::INFINITY, f32::min);
    let max_y = boxes
        .iter()
        .map(|b| b.rect.origin.y + b.rect.size.height)
        .fold(f32::NEG_INFINITY, f32::max);

    let center_x = (min_x + max_x) * 0.5;
    let center_y = (min_y + max_y) * 0.5;

    let mut moves = Vec::with_capacity(boxes.len());
    let mut changed = false;
    for b in boxes {
        let mut next_left = b.rect.origin.x;
        let mut next_top = b.rect.origin.y;
        match alignment {
            NodeAlignment::Left => next_left = min_x,
            NodeAlignment::HorizontalCenter => next_left = center_x - b.rect.size.width * 0.5,
            NodeAlignment::Right => next_left = max_x - b.rect.size.width,
            NodeAlignment::Top => next_top = min_y,
            NodeAlignment::VerticalCenter => next_top = center_y - b.rect.size.height * 0.5,
            NodeAlignment::Bottom => next_top = max_y - b.rect.size.height,
        }
        let next_pos = CanvasPoint::new(
            next_left + b.rect.size.width * b.origin.0,
            next_top + b.rect.size.height * b.origin.1,
        );
        if !next_pos.is_finite() {
            return None;
        }
        if (next_pos.x - b.pos.x).abs() > 1e-3 || (next_pos.y - b.pos.y).abs() > 1e-3 {
            changed = true;
            moves.push((b.id, next_pos));
        }
    }

    changed.then_some(GraphChange::MoveNodes(moves))
}

/// Evenly distributes gaps between three or more nodes along `axis`, keeping the first and last
/// nodes in box-center order fixed. Ties are ordered by box start and then node ID.
/// Returns an origin-preserving [`GraphChange::MoveNodes`] edit. Gaps may be negative (overlap).
/// Returns `None` if equal gaps would change the order or no nodes need to move.
#[must_use]
pub fn distribute_nodes<S: GraphSource + ?Sized>(
    source: &S,
    nodes: impl IntoIterator<Item = NodeId>,
    axis: DistributeAxis,
    node_sizes: &BTreeMap<NodeId, CanvasSize>,
    default_size: CanvasSize,
) -> Option<GraphChange> {
    let mut boxes = resolve_boxes(source, nodes, node_sizes, default_size);
    if boxes.len() < 3 {
        return None;
    }

    let interval = |b: &ResolvedNodeBox| match axis {
        DistributeAxis::Horizontal => (b.rect.origin.x, b.rect.size.width),
        DistributeAxis::Vertical => (b.rect.origin.y, b.rect.size.height),
    };
    let compare = |a: &ResolvedNodeBox, b: &ResolvedNodeBox| {
        let (a_start, a_extent) = interval(a);
        let (b_start, b_extent) = interval(b);
        (a_start + a_extent * 0.5)
            .total_cmp(&(b_start + b_extent * 0.5))
            .then_with(|| a_start.total_cmp(&b_start))
            .then_with(|| a.id.cmp(&b.id))
    };
    boxes.sort_unstable_by(compare);
    let (first, rest) = boxes.split_first()?;
    let (last, middle) = rest.split_last()?;

    let (first_start, first_extent) = interval(first);
    let (last_start, _) = interval(last);
    let available = f64::from(last_start) - f64::from(first_start) - f64::from(first_extent);
    let occupied: f64 = middle.iter().map(|b| f64::from(interval(b).1)).sum();
    let gap = (available - occupied) / (middle.len() + 1) as f64;

    let mut cursor = f64::from(first_start) + f64::from(first_extent) + gap;
    let mut previous = *first;
    let mut moves = Vec::new();
    for mut b in middle.iter().copied() {
        let (_, extent) = interval(&b);
        let (pos, start, origin) = match axis {
            DistributeAxis::Horizontal => (&mut b.pos.x, &mut b.rect.origin.x, b.origin.0),
            DistributeAxis::Vertical => (&mut b.pos.y, &mut b.rect.origin.y, b.origin.1),
        };
        let offset = extent * origin;
        let next_pos = checked_f32(cursor + f64::from(offset))?;
        cursor += f64::from(extent) + gap;
        if (next_pos - *pos).abs() > 1e-3 {
            *pos = next_pos;
            *start = next_pos - offset;
            if !b.rect.is_positive_finite() {
                return None;
            }
            moves.push((b.id, b.pos));
        }

        // Check the same order a subsequent call will see after rounding and change filtering.
        if compare(&previous, &b).is_gt() {
            return None;
        }
        previous = b;
    }
    (compare(&previous, last).is_le() && !moves.is_empty()).then_some(GraphChange::MoveNodes(moves))
}

/// Computes a padded canvas rectangle wrapping `nodes` (ideal for creating a `Node::group_frame`
/// around a selection). Returns `None` if `padding` is non-finite/negative or no valid nodes exist.
#[must_use]
pub fn group_bounds_for_nodes<S: GraphSource + ?Sized>(
    source: &S,
    nodes: impl IntoIterator<Item = NodeId>,
    node_sizes: &BTreeMap<NodeId, CanvasSize>,
    default_size: CanvasSize,
    padding: GroupPadding,
) -> Option<CanvasRect> {
    if !padding.is_valid() {
        return None;
    }
    let boxes = resolve_boxes(source, nodes, node_sizes, default_size);
    let mut union: Option<CanvasRect> = None;
    for b in boxes {
        union = Some(match union {
            Some(acc) => acc.union(b.rect)?,
            None => b.rect,
        });
    }
    padded_bounds(union?, padding)
}

/// Convenience wrapper around [`align_nodes`] reading measured sizes directly from `view`.
#[must_use]
pub fn align_nodes_in_view<S: GraphSource + ?Sized>(
    source: &S,
    view: &jellyflow::CanvasView,
    nodes: impl IntoIterator<Item = NodeId>,
    alignment: NodeAlignment,
) -> Option<GraphChange> {
    let sizes = view.measured_node_sizes();
    align_nodes(source, nodes, alignment, &sizes, view.default_node_size())
}

/// Convenience wrapper around [`distribute_nodes`] reading measured sizes directly from `view`.
#[must_use]
pub fn distribute_nodes_in_view<S: GraphSource + ?Sized>(
    source: &S,
    view: &jellyflow::CanvasView,
    nodes: impl IntoIterator<Item = NodeId>,
    axis: DistributeAxis,
) -> Option<GraphChange> {
    let sizes = view.measured_node_sizes();
    distribute_nodes(source, nodes, axis, &sizes, view.default_node_size())
}

/// Convenience wrapper around [`group_bounds_for_nodes`] reading measured sizes directly from `view`.
#[must_use]
pub fn group_bounds_in_view<S: GraphSource + ?Sized>(
    source: &S,
    view: &jellyflow::CanvasView,
    nodes: impl IntoIterator<Item = NodeId>,
    padding: GroupPadding,
) -> Option<CanvasRect> {
    let sizes = view.measured_node_sizes();
    group_bounds_for_nodes(source, nodes, &sizes, view.default_node_size(), padding)
}
