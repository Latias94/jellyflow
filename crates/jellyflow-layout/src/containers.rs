use std::collections::{BTreeMap, HashMap};

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, GraphChange, GraphSource, NodeId, NodeSizing,
    model::valid_origin,
};
use serde::{Deserialize, Serialize};

use crate::projection::{checked_f32, checked_point, rect_at, resolved_rect};
use crate::{GroupPadding, LayoutNodePosition, LayoutOptions, LayoutResult};

/// Sizing policy governing how container frames are fitted around their members.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ContainerFitMode {
    /// Tightly wrap members + padding, both expanding and shrinking containers (ideal for Auto Layout).
    #[default]
    Tight,
    /// Expand only along edges where members + padding protrude outside the container's current
    /// bounds; preserves any extra room manually resized by the user (never shrinks).
    ExpandOnly,
}

/// Fits all visible container frames tightly around their current measured members in `view`
/// without requiring the caller to construct a synthetic [`LayoutResult`].
#[must_use]
pub fn fit_containers_in_view<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    padding: GroupPadding,
) -> Vec<GraphChange> {
    fit_containers_after_moves_with_mode(source, view, &[], padding, ContainerFitMode::Tight)
}

/// Fits all visible container frames around their current measured members in `view` using `mode`.
#[must_use]
pub fn fit_containers_in_view_with_mode<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    padding: GroupPadding,
    mode: ContainerFitMode,
) -> Vec<GraphChange> {
    fit_containers_after_moves_with_mode(source, view, &[], padding, mode)
}

/// Fits all visible container frames tightly around their measured members after applying `moves`
/// (e.g. immediately after `align_nodes` or `distribute_nodes`) in a single atomic batch.
#[must_use]
pub fn fit_containers_after_moves<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    moves: &[(NodeId, CanvasPoint)],
    padding: GroupPadding,
) -> Vec<GraphChange> {
    fit_containers_after_moves_with_mode(source, view, moves, padding, ContainerFitMode::Tight)
}

/// Fits all visible container frames around their measured members after applying `moves` using
/// `mode` (use [`ContainerFitMode::ExpandOnly`] after interactive card drags so user-resized
/// frames never snap back).
#[must_use]
pub fn fit_containers_after_moves_with_mode<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    moves: &[(NodeId, CanvasPoint)],
    padding: GroupPadding,
    mode: ContainerFitMode,
) -> Vec<GraphChange> {
    let options = LayoutOptions::from_view(source, view);
    let moved: HashMap<NodeId, CanvasPoint> = moves.iter().copied().collect();
    let mut placed = Vec::new();
    source.for_each_node(&mut |node| {
        if node.hidden || node.is_container {
            return;
        }
        let pos = moved.get(&node.id).copied().unwrap_or(node.pos);
        if let Ok((base_rect, _)) =
            resolved_rect(&node, &options.node_sizes, options.default_node_size)
            && let Some(rect) = rect_at(pos, base_rect.size, node.origin)
            && let Some(center) = rect.center()
        {
            placed.push(LayoutNodePosition {
                node: node.id,
                pos,
                center,
                size: rect.size,
            });
        }
    });
    let current = LayoutResult::default().with_nodes(placed);
    fit_containers_to_members_with_mode(source, &current, &options, padding, mode)
}

/// Fits all visible container frames tightly around their current members using an explicit
/// `node_sizes` map (ideal for headless pre-mount setup or pure graph mutations).
#[must_use]
pub fn fit_containers_with_sizes<S: GraphSource + ?Sized>(
    source: &S,
    node_sizes: &BTreeMap<NodeId, CanvasSize>,
    default_node_size: CanvasSize,
    padding: GroupPadding,
) -> Vec<GraphChange> {
    fit_containers_with_sizes_with_mode(
        source,
        node_sizes,
        default_node_size,
        padding,
        ContainerFitMode::Tight,
    )
}

/// Fits all visible container frames around their current members using an explicit `node_sizes`
/// map and [`ContainerFitMode`].
#[must_use]
pub fn fit_containers_with_sizes_with_mode<S: GraphSource + ?Sized>(
    source: &S,
    node_sizes: &BTreeMap<NodeId, CanvasSize>,
    default_node_size: CanvasSize,
    padding: GroupPadding,
    mode: ContainerFitMode,
) -> Vec<GraphChange> {
    let options = LayoutOptions::default()
        .with_node_sizes(node_sizes.clone())
        .with_default_node_size(default_node_size);
    let mut placed = Vec::new();
    source.for_each_node(&mut |node| {
        if node.hidden || node.is_container {
            return;
        }
        if let Ok((rect, _)) = resolved_rect(&node, &options.node_sizes, options.default_node_size)
            && let Some(center) = rect.center()
        {
            placed.push(LayoutNodePosition {
                node: node.id,
                pos: node.pos,
                center,
                size: rect.size,
            });
        }
    });
    let current = LayoutResult::default().with_nodes(placed);
    fit_containers_to_members_with_mode(source, &current, &options, padding, mode)
}

/// Fits visible frames tightly around their members, innermost first, using the proposed layout
/// positions. Append these edits after [`LayoutResult::into_move_change`]. Unmoved members still
/// contribute their current bounds. Fits are limited to frames affected by the proposed layout.
/// Frames with invalid member geometry and their ancestors are left unchanged.
#[must_use]
pub fn fit_containers_to_members<S: GraphSource + ?Sized>(
    source: &S,
    layout: &LayoutResult,
    options: &LayoutOptions,
    padding: GroupPadding,
) -> Vec<GraphChange> {
    fit_containers_to_members_with_mode(source, layout, options, padding, ContainerFitMode::Tight)
}

/// Fits visible frames around their members, innermost first, using `mode` (`Tight` or `ExpandOnly`).
#[must_use]
pub fn fit_containers_to_members_with_mode<S: GraphSource + ?Sized>(
    source: &S,
    layout: &LayoutResult,
    options: &LayoutOptions,
    padding: GroupPadding,
    mode: ContainerFitMode,
) -> Vec<GraphChange> {
    if layout.nodes.is_empty()
        || !padding.is_valid()
        || !options.default_node_size.is_positive_finite()
    {
        return Vec::new();
    }
    let proposed: HashMap<_, _> = layout.nodes.iter().map(|node| (node.node, node)).collect();
    let mut frames = Vec::new();
    let mut frame_indices = HashMap::new();
    let mut cards = Vec::new();
    source.for_each_node(&mut |node| {
        if (!node.is_container && node.container.is_none()) || (node.hidden && !node.is_container) {
            return;
        }
        let placed = proposed.get(&node.id);
        let anchored = options.anchor_node == Some(node.id);
        let pos = if anchored && node.is_container {
            node.pos
        } else {
            placed.map_or(node.pos, |placed| placed.pos)
        };
        let rect = if !node.hidden && node.sizing.is_valid() && valid_origin(node.origin) {
            match placed {
                Some(placed) => rect_at(pos, placed.size, node.origin),
                None => resolved_rect(&node, &options.node_sizes, options.default_node_size)
                    .ok()
                    .map(|(rect, _)| rect),
            }
        } else {
            None
        };
        let dirty = !node.hidden && placed.is_some();
        if node.is_container {
            frame_indices.insert(node.id, frames.len());
            frames.push(Frame {
                id: node.id,
                parent: node.container,
                rect,
                pos,
                sizing: node.sizing,
                origin: node.origin,
                anchored,
                hidden: node.hidden,
                members: MemberBounds {
                    dirty,
                    invalid: !node.hidden && rect.is_none(),
                    ..MemberBounds::default()
                },
            });
        } else if let Some(parent) = node.container {
            cards.push((parent, rect, dirty));
        }
    });

    for (parent, rect, dirty) in cards {
        if let Some(&index) = frame_indices.get(&parent) {
            frames[index].members.add(rect, dirty);
        }
    }
    let parents: Vec<_> = frames
        .iter()
        .map(|frame| frame.parent.and_then(|id| frame_indices.get(&id).copied()))
        .collect();
    let mut positions = Vec::new();
    let mut changes = Vec::new();
    for index in children_first(&parents) {
        let frame = &frames[index];
        let mut rect = frame.rect;
        if !frame.hidden
            && frame.members.dirty
            && !frame.members.invalid
            && let Some((fit, pos)) = frame.fit(padding, mode)
        {
            rect = Some(fit);
            if frame.pos != pos {
                positions.push((frame.id, pos));
            }
            let sizing = NodeSizing::fixed_size(fit.size);
            if frame.sizing != sizing {
                changes.push(GraphChange::ResizeNode {
                    node: frame.id,
                    sizing,
                });
            }
        }
        let dirty = frame.members.dirty;
        if let Some(parent) = parents[index] {
            if frame.members.invalid {
                frames[parent].members.add(None, dirty);
            } else if let Some(rect) = if frame.hidden {
                frame.members.rect
            } else {
                rect
            } {
                frames[parent].members.add(Some(rect), dirty);
            }
        }
    }
    if !positions.is_empty() {
        changes.insert(0, GraphChange::MoveNodes(positions));
    }
    changes
}

struct Frame {
    id: NodeId,
    parent: Option<NodeId>,
    rect: Option<CanvasRect>,
    pos: CanvasPoint,
    sizing: NodeSizing,
    origin: (f32, f32),
    anchored: bool,
    hidden: bool,
    members: MemberBounds,
}

impl Frame {
    fn fit(
        &self,
        padding: GroupPadding,
        mode: ContainerFitMode,
    ) -> Option<(CanvasRect, CanvasPoint)> {
        let padded = padded_bounds(self.members.rect?, padding)?;
        let fit = match mode {
            ContainerFitMode::Tight => padded,
            ContainerFitMode::ExpandOnly => match self.rect {
                Some(current) => {
                    let expanded = current.union(padded)?;
                    if expanded == current {
                        return None;
                    }
                    expanded
                }
                None => padded,
            },
        };
        if self.anchored {
            let fitted = anchored_bounds(self.pos, self.origin, self.rect?.size, fit)?;
            Some((fitted, self.pos))
        } else {
            let pos = checked_point(
                f64::from(fit.left()) + f64::from(fit.size.width) * f64::from(self.origin.0),
                f64::from(fit.top()) + f64::from(fit.size.height) * f64::from(self.origin.1),
            )?;
            Some((fit, pos))
        }
    }
}

#[derive(Default)]
struct MemberBounds {
    rect: Option<CanvasRect>,
    dirty: bool,
    invalid: bool,
}

impl MemberBounds {
    fn add(&mut self, rect: Option<CanvasRect>, dirty: bool) {
        self.dirty |= dirty;
        if !self.invalid {
            self.rect = rect.and_then(|rect| match self.rect {
                None => Some(rect),
                Some(bounds) => bounds.union(rect),
            });
            self.invalid = self.rect.is_none();
        }
    }
}

pub(crate) fn children_first(parents: &[Option<usize>]) -> Vec<usize> {
    let mut pending = vec![0; parents.len()];
    for &parent in parents.iter().flatten() {
        pending[parent] += 1;
    }
    let mut order: Vec<_> = (0..parents.len())
        .filter(|&index| pending[index] == 0)
        .collect();
    let mut cursor = 0;
    while let Some(&index) = order.get(cursor) {
        cursor += 1;
        if let Some(parent) = parents[index] {
            pending[parent] -= 1;
            if pending[parent] == 0 {
                order.push(parent);
            }
        }
    }
    order
}

pub(crate) fn padded_bounds(inner: CanvasRect, padding: GroupPadding) -> Option<CanvasRect> {
    let rect = CanvasRect::new(
        CanvasPoint::new(inner.left() - padding.left, inner.top() - padding.top),
        CanvasSize::new(
            inner.size.width + padding.left + padding.right,
            inner.size.height + padding.top + padding.bottom,
        ),
    );
    rect.is_positive_finite().then_some(rect)
}

pub(crate) fn anchored_bounds(
    pos: CanvasPoint,
    origin: (f32, f32),
    minimum: CanvasSize,
    inner: CanvasRect,
) -> Option<CanvasRect> {
    fn extent(pos: f32, origin: f32, min: f32, max: f32, size: f32) -> Option<f32> {
        let before = f64::from(pos) - f64::from(min);
        let after = f64::from(max) - f64::from(pos);
        let origin = f64::from(origin);
        let mut extent = f64::from(size);
        if before > 0.0 {
            extent = extent.max(before / origin);
        }
        if after > 0.0 {
            extent = extent.max(after / (1.0 - origin));
        }
        let rounded = checked_f32(extent)?;
        Some(if f64::from(rounded) < extent {
            rounded.next_up()
        } else {
            rounded
        })
    }
    let width = extent(pos.x, origin.0, inner.left(), inner.right(), minimum.width)?;
    let height = extent(pos.y, origin.1, inner.top(), inner.bottom(), minimum.height)?;
    rect_at(pos, CanvasSize::new(width, height), origin)
}
