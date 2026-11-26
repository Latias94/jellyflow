use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, GraphChange, GraphSource, NodeId, model::normalized_origin,
};

/// Edge or center alignment target for [`align_nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeAlignment {
    Left,
    HorizontalCenter,
    Right,
    Top,
    VerticalCenter,
    Bottom,
}

/// Distribution axis for [`distribute_nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DistributeAxis {
    Horizontal,
    Vertical,
}

/// Asymmetric padding around contained nodes when computing a group/comment frame rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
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
        let size = facts
            .size
            .filter(|s| s.is_positive_finite())
            .or_else(|| {
                node_sizes
                    .get(&id)
                    .copied()
                    .filter(|s| s.is_positive_finite())
            })
            .unwrap_or(fallback);
        let origin = normalized_origin(facts.origin);
        let rect = CanvasRect::new(
            CanvasPoint::new(
                facts.pos.x - size.width * origin.0,
                facts.pos.y - size.height * origin.1,
            ),
            size,
        );
        if rect.is_positive_finite() {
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
        if (next_pos.x - b.pos.x).abs() > 1e-3 || (next_pos.y - b.pos.y).abs() > 1e-3 {
            changed = true;
            moves.push((b.id, next_pos));
        }
    }

    changed.then_some(GraphChange::MoveNodes(moves))
}

/// Evenly distributes spacing between three or more nodes along `axis` (keeping the two outermost
/// nodes pinned), returning an origin-preserving [`GraphChange::MoveNodes`] edit.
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

    match axis {
        DistributeAxis::Horizontal => {
            boxes.sort_by(|a, b| {
                a.rect
                    .origin
                    .x
                    .total_cmp(&b.rect.origin.x)
                    .then_with(|| a.id.cmp(&b.id))
            });
            let first = boxes.first()?;
            let last = boxes.last()?;
            let span = (last.rect.origin.x + last.rect.size.width) - first.rect.origin.x;
            let total_w: f32 = boxes.iter().map(|b| b.rect.size.width).sum();
            let gap = (span - total_w) / (boxes.len() - 1) as f32;

            let mut cursor = first.rect.origin.x + first.rect.size.width + gap;
            let mut moves = Vec::new();
            for b in &boxes[1..boxes.len() - 1] {
                let next_pos = CanvasPoint::new(cursor + b.rect.size.width * b.origin.0, b.pos.y);
                if (next_pos.x - b.pos.x).abs() > 1e-3 {
                    moves.push((b.id, next_pos));
                }
                cursor += b.rect.size.width + gap;
            }
            (!moves.is_empty()).then_some(GraphChange::MoveNodes(moves))
        }
        DistributeAxis::Vertical => {
            boxes.sort_by(|a, b| {
                a.rect
                    .origin
                    .y
                    .total_cmp(&b.rect.origin.y)
                    .then_with(|| a.id.cmp(&b.id))
            });
            let first = boxes.first()?;
            let last = boxes.last()?;
            let span = (last.rect.origin.y + last.rect.size.height) - first.rect.origin.y;
            let total_h: f32 = boxes.iter().map(|b| b.rect.size.height).sum();
            let gap = (span - total_h) / (boxes.len() - 1) as f32;

            let mut cursor = first.rect.origin.y + first.rect.size.height + gap;
            let mut moves = Vec::new();
            for b in &boxes[1..boxes.len() - 1] {
                let next_pos = CanvasPoint::new(b.pos.x, cursor + b.rect.size.height * b.origin.1);
                if (next_pos.y - b.pos.y).abs() > 1e-3 {
                    moves.push((b.id, next_pos));
                }
                cursor += b.rect.size.height + gap;
            }
            (!moves.is_empty()).then_some(GraphChange::MoveNodes(moves))
        }
    }
}

/// Computes a padded canvas rectangle wrapping `nodes` (ideal for creating a `Node::group_frame`
/// around a selection).
#[must_use]
pub fn group_bounds_for_nodes<S: GraphSource + ?Sized>(
    source: &S,
    nodes: impl IntoIterator<Item = NodeId>,
    node_sizes: &BTreeMap<NodeId, CanvasSize>,
    default_size: CanvasSize,
    padding: GroupPadding,
) -> Option<CanvasRect> {
    let boxes = resolve_boxes(source, nodes, node_sizes, default_size);
    let mut union: Option<CanvasRect> = None;
    for b in boxes {
        union = Some(match union {
            Some(acc) => acc.union(b.rect)?,
            None => b.rect,
        });
    }
    let inner = union?;
    let top = padding.top.max(0.0);
    let right = padding.right.max(0.0);
    let bottom = padding.bottom.max(0.0);
    let left = padding.left.max(0.0);
    let rect = CanvasRect::new(
        CanvasPoint::new(inner.origin.x - left, inner.origin.y - top),
        CanvasSize::new(
            inner.size.width + left + right,
            inner.size.height + top + bottom,
        ),
    );
    rect.is_positive_finite().then_some(rect)
}
