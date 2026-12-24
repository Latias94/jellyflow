//! Pure container rectangle fitting and the gesture-side expansion pass.

use std::collections::BTreeMap;

use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, CanvasRect, CanvasSize};
use crate::ids::NodeId;
use crate::model::{NodeSizing, normalized_origin};
use crate::store::{GraphChange, GraphSource};
use crate::view::CanvasView;

/// Pads `members` by `[left, top, right, bottom]` and includes `current` when growing an existing
/// frame. Pass `None` to fit the bounds tightly around the padded members.
#[must_use]
pub fn fit_container_rect(
    current: Option<CanvasRect>,
    members: CanvasRect,
    [left, top, right, bottom]: [f32; 4],
) -> Option<CanvasRect> {
    if !members.is_finite()
        || [left, top, right, bottom]
            .iter()
            .any(|&v| !v.is_finite() || v < 0.0)
    {
        return None;
    }
    let padded = CanvasRect::new(
        CanvasPoint::new(members.left() - left, members.top() - top),
        CanvasSize::new(
            members.size.width + left + right,
            members.size.height + top + bottom,
        ),
    );
    if !padded.is_positive_finite() {
        return None;
    }
    current.map_or(Some(padded), |rect| rect.union(padded))
}

pub(super) fn expanded_containers<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    proposed: BTreeMap<NodeId, CanvasRect>,
    containers: &crate::FxHashMap<NodeId, Option<NodeId>>,
    header: Option<f32>,
) -> BTreeMap<NodeId, CanvasRect> {
    let policy = source.policy();
    let top = header
        .filter(|h| h.is_finite())
        .unwrap_or_default()
        .max(16.);
    let rest_rect = |id| view.node_rect(source, id);
    let base_rect = |id| proposed.get(&id).copied().or_else(|| rest_rect(id));
    let mut parents = BTreeMap::new();
    let mut expanding = FxHashSet::default();

    for (&id, &rect) in &proposed {
        let Some(node) = source.node(id).filter(|n| n.expand_container) else {
            continue;
        };
        let owner = |id, current| containers.get(&id).copied().unwrap_or(current);
        let Some(mut parent) = owner(id, node.container) else {
            continue;
        };
        if node.container == Some(parent)
            && let (Some(rest), Some(parent_rest), Some(parent_live)) =
                (rest_rect(id), rest_rect(parent), proposed.get(&parent))
            && rest.size == rect.size
            && parent_rest.size == parent_live.size
            && rect.origin - rest.origin == parent_live.origin - parent_rest.origin
        {
            continue;
        }
        expanding.insert(id);
        let mut child = id;
        while crate::store::container_is_growable(source, view, &policy, parent) {
            if parents.contains_key(&child) || base_rect(parent).is_none() {
                break;
            }
            parents.insert(child, parent);
            child = parent;
            let Some(next) = owner(child, source.node(parent).and_then(|frame| frame.container))
            else {
                break;
            };
            parent = next;
        }
    }

    // An expanded child frame contributes its final rectangle to its parent exactly once.
    // Edges of cyclic owner chains never reach the work queue.
    let mut pending = BTreeMap::new();
    for (&child, &parent) in &parents {
        pending.entry(child).or_insert(0_usize);
        *pending.entry(parent).or_insert(0) += 1;
    }
    let mut ready: Vec<_> = pending
        .iter()
        .filter_map(|(&id, &count)| (count == 0).then_some(id))
        .collect();
    let mut fitted = BTreeMap::new();
    let mut cursor = 0;
    while let Some(&id) = ready.get(cursor) {
        cursor += 1;
        let Some(&parent) = parents.get(&id) else {
            continue;
        };
        if (expanding.contains(&id) || fitted.contains_key(&id))
            && let Some(member) = fitted.get(&id).copied().or_else(|| base_rect(id))
            && let Some(frame) = fitted.get(&parent).copied().or_else(|| base_rect(parent))
            && let Some(next) = fit_container_rect(Some(frame), member, [16., top, 16., 16.])
            && next != frame
        {
            fitted.insert(parent, next);
        }
        if let Some(count) = pending.get_mut(&parent) {
            *count -= 1;
            if *count == 0 {
                ready.push(parent);
            }
        }
    }
    fitted
}

pub(super) fn expanded_container_changes<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    fitted: &BTreeMap<NodeId, CanvasRect>,
) -> impl Iterator<Item = GraphChange> {
    fitted
        .iter()
        .filter_map(move |(&node, &rect)| {
            if view.locks_node_coordinates(node) {
                return None;
            }
            let facts = source.node(node)?;
            let anchor = position_in_rect(rect, normalized_origin(facts.origin));
            let pos = facts.pos + (anchor - view.view_resting_pos(node)?);
            let mut changes = [None, None];
            if pos != facts.pos {
                changes[0] = Some(GraphChange::MoveNodes(vec![(node, pos)]));
            }
            let sizing = NodeSizing::fixed_size(rect.size);
            if sizing != facts.sizing {
                changes[1] = Some(GraphChange::ResizeNode { node, sizing });
            }
            Some(changes.into_iter().flatten())
        })
        .flatten()
}

pub(super) fn position_in_rect(rect: CanvasRect, origin: (f32, f32)) -> CanvasPoint {
    CanvasPoint::new(
        rect.left() + rect.size.width * origin.0,
        rect.top() + rect.size.height * origin.1,
    )
}

pub(super) fn drag_destination(
    view: &CanvasView,
    node: NodeId,
    pos: CanvasPoint,
    delta: CanvasPoint,
) -> Option<CanvasPoint> {
    let target = pos + delta;
    (!view.locks_node_coordinates(node) && target != pos && target.is_finite()).then_some(target)
}

pub(super) fn translated_rects<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    origins: &[(NodeId, CanvasPoint)],
    delta: CanvasPoint,
) -> BTreeMap<NodeId, CanvasRect> {
    origins
        .iter()
        .filter_map(|&(id, _)| {
            drag_destination(view, id, source.node(id)?.pos, delta)?;
            Some((id, view.node_rect(source, id)?.translated(delta)?))
        })
        .collect()
}
