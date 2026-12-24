use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, GraphChange, GraphSource, NodeFacts, NodeId,
    model::normalized_origin,
};
use serde::{Deserialize, Serialize};

use crate::containers::{carry_collapsed_members, padded_bounds};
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

impl From<jellyflow::ContainerPadding> for GroupPadding {
    fn from([left, top, right, bottom]: jellyflow::ContainerPadding) -> Self {
        Self::new(top, right, bottom, left)
    }
}

impl From<GroupPadding> for jellyflow::ContainerPadding {
    fn from(padding: GroupPadding) -> Self {
        padding.into_container_padding()
    }
}

impl GroupPadding {
    #[must_use]
    pub const fn all(padding: f32) -> Self {
        Self::new(padding, padding, padding, padding)
    }

    /// Takes top, right, bottom, left. Core padding arrays convert in LTRB order.
    #[must_use]
    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    /// Converts top, right, bottom, left padding into core [`jellyflow::ContainerPadding`] (LTRB).
    #[must_use]
    pub const fn into_container_padding(self) -> jellyflow::ContainerPadding {
        jellyflow::container_padding_trbl(self.top, self.right, self.bottom, self.left)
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
    anchor_offset: CanvasPoint,
    rect: CanvasRect,
    fixed: bool,
}

fn resolve_boxes<S: GraphSource + ?Sized>(
    source: &S,
    nodes: impl IntoIterator<Item = NodeId>,
    resolve: impl Fn(&NodeFacts<'_>) -> Option<(CanvasRect, CanvasSize)>,
) -> Vec<ResolvedNodeBox> {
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
        if let Some((rect, expanded_size)) = resolve(&facts) {
            let origin = normalized_origin(facts.origin);
            out.push(ResolvedNodeBox {
                id,
                pos: facts.pos,
                fixed: false,
                anchor_offset: CanvasPoint::new(
                    expanded_size.width * origin.0,
                    expanded_size.height * origin.1,
                ),
                rect,
            });
        }
    }
    out
}

fn document_boxes<S: GraphSource + ?Sized>(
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
    resolve_boxes(source, nodes, |node| {
        let (rect, _) = resolved_rect(node, node_sizes, fallback).ok()?;
        Some((rect, rect.size))
    })
}

fn view_boxes<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    nodes: impl IntoIterator<Item = NodeId>,
) -> Vec<ResolvedNodeBox> {
    let mut boxes = resolve_boxes(source, nodes, |node| {
        let id = node.id;
        if !view.is_node_effectively_visible(id) {
            return None;
        }
        let rect = view
            .node_rect(source, id)
            .filter(|rect| rect.is_positive_finite())?;
        let size = view.expanded_node_rect(id)?.size;
        Some((rect, size))
    });
    for b in &mut boxes {
        b.pos = view.view_resting_pos(b.id).unwrap_or(b.pos);
        b.fixed = view.locks_node_coordinates(b.id)
            || (view.is_projected_view()
                && view.is_container_collapsed(b.id)
                && view
                    .container_descendants(b.id)
                    .into_iter()
                    .any(|member| view.locks_node_coordinates(member)));
    }
    boxes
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
    let boxes = document_boxes(source, nodes, node_sizes, default_size);
    align_boxes(boxes, alignment).map(GraphChange::MoveNodes)
}

fn align_boxes(
    boxes: Vec<ResolvedNodeBox>,
    alignment: NodeAlignment,
) -> Option<Vec<(NodeId, CanvasPoint)>> {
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
    for b in boxes {
        if b.fixed {
            continue;
        }
        let mut next_pos = b.pos;
        match alignment {
            NodeAlignment::Left => next_pos.x = min_x + b.anchor_offset.x,
            NodeAlignment::HorizontalCenter => {
                next_pos.x = center_x - b.rect.size.width * 0.5 + b.anchor_offset.x
            }
            NodeAlignment::Right => next_pos.x = max_x - b.rect.size.width + b.anchor_offset.x,
            NodeAlignment::Top => next_pos.y = min_y + b.anchor_offset.y,
            NodeAlignment::VerticalCenter => {
                next_pos.y = center_y - b.rect.size.height * 0.5 + b.anchor_offset.y
            }
            NodeAlignment::Bottom => next_pos.y = max_y - b.rect.size.height + b.anchor_offset.y,
        }
        if !next_pos.is_finite() {
            return None;
        }
        if (next_pos.x - b.pos.x).abs() > 1e-3 || (next_pos.y - b.pos.y).abs() > 1e-3 {
            moves.push((b.id, next_pos));
        }
    }

    (!moves.is_empty()).then_some(moves)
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
    let boxes = document_boxes(source, nodes, node_sizes, default_size);
    distribute_boxes(boxes, axis).map(GraphChange::MoveNodes)
}

fn distribute_boxes(
    mut boxes: Vec<ResolvedNodeBox>,
    axis: DistributeAxis,
) -> Option<Vec<(NodeId, CanvasPoint)>> {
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
    // A locked interior card is the end of one interval and the start of the next.
    let mut moves = Vec::new();
    let mut begin = 0;
    for end in 1..boxes.len() {
        if !boxes[end].fixed && end + 1 != boxes.len() {
            continue;
        }
        let (first, rest) = boxes[begin..=end].split_first()?;
        let (last, middle) = rest.split_last()?;

        let (first_start, first_extent) = interval(first);
        let (last_start, _) = interval(last);
        let available = f64::from(last_start) - f64::from(first_start) - f64::from(first_extent);
        let occupied: f64 = middle.iter().map(|b| f64::from(interval(b).1)).sum();
        let gap = (available - occupied) / (middle.len() + 1) as f64;

        let mut cursor = f64::from(first_start) + f64::from(first_extent) + gap;
        let mut previous = *first;

        for mut b in middle.iter().copied() {
            let (_, extent) = interval(&b);
            let (pos, start, offset) = match axis {
                DistributeAxis::Horizontal => {
                    (&mut b.pos.x, &mut b.rect.origin.x, b.anchor_offset.x)
                }
                DistributeAxis::Vertical => (&mut b.pos.y, &mut b.rect.origin.y, b.anchor_offset.y),
            };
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
        if compare(&previous, last).is_gt() {
            return None;
        }
        begin = end;
    }
    (!moves.is_empty()).then_some(moves)
}

/// Computes a padded canvas rectangle wrapping `nodes` (ideal for creating a `Node::group_frame`
/// around a selection). Returns `None` if `padding` is non-finite/negative or no valid nodes exist.
#[must_use]
pub fn group_bounds_for_nodes<S: GraphSource + ?Sized>(
    source: &S,
    nodes: impl IntoIterator<Item = NodeId>,
    node_sizes: &BTreeMap<NodeId, CanvasSize>,
    default_size: CanvasSize,
    padding: impl Into<GroupPadding>,
) -> Option<CanvasRect> {
    bounds_for_boxes(
        document_boxes(source, nodes, node_sizes, default_size),
        padding.into(),
    )
}

fn bounds_for_boxes(boxes: Vec<ResolvedNodeBox>, padding: GroupPadding) -> Option<CanvasRect> {
    if !padding.is_valid() {
        return None;
    }
    let mut union: Option<CanvasRect> = None;
    for b in boxes {
        union = Some(match union {
            Some(acc) => acc.union(b.rect)?,
            None => b.rect,
        });
    }
    padded_bounds(union?, padding)
}

/// Aligns effectively visible nodes at their resting view rectangles, carrying folded members.
#[must_use]
pub fn align_nodes_in_view<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    nodes: impl IntoIterator<Item = NodeId>,
    alignment: NodeAlignment,
) -> Option<GraphChange> {
    let moves = align_boxes(view_boxes(source, view, nodes), alignment)?;
    with_view_carry(source, view, moves)
}

/// Distributes effectively visible nodes between fixed endpoints and locked reference cards.
/// A folded container stays fixed if any of its carried members is locked.
#[must_use]
pub fn distribute_nodes_in_view<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    nodes: impl IntoIterator<Item = NodeId>,
    axis: DistributeAxis,
) -> Option<GraphChange> {
    let moves = distribute_boxes(view_boxes(source, view, nodes), axis)?;
    with_view_carry(source, view, moves)
}

/// Wraps the resting view rectangles of effectively visible nodes with padding.
#[must_use]
pub fn group_bounds_in_view<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    nodes: impl IntoIterator<Item = NodeId>,
    padding: impl Into<GroupPadding>,
) -> Option<CanvasRect> {
    bounds_for_boxes(view_boxes(source, view, nodes), padding.into())
}

fn with_view_carry<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    mut moves: Vec<(NodeId, CanvasPoint)>,
) -> Option<GraphChange> {
    carry_collapsed_members(
        source,
        &mut moves,
        |id| view.is_container_collapsed(id),
        |node| view.view_resting_pos(node.id).unwrap_or(node.pos),
        |node| !view.is_node_effectively_visible(node.id),
        |_, pos, previous| pos != previous,
    )?;
    let change = GraphChange::MoveNodes(moves);
    view.first_locked_coordinate_write(source, std::slice::from_ref(&change))
        .is_none()
        .then_some(change)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_padding_converts_to_and_from_container_padding() {
        const PADDING: GroupPadding = GroupPadding::new(44.0, 24.0, 18.0, 12.0);
        const CORE: jellyflow::ContainerPadding = PADDING.into_container_padding();
        assert_eq!(
            CORE,
            jellyflow::container_padding_trbl(44.0, 24.0, 18.0, 12.0)
        );
        assert_eq!(CORE, [12.0, 44.0, 24.0, 18.0]);
        assert_eq!(jellyflow::ContainerPadding::from(PADDING), CORE);
        assert_eq!(GroupPadding::from(CORE), PADDING);
    }
}
