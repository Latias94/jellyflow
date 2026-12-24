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

#[derive(Debug, Clone, Default)]
pub(super) struct FitScratch {
    pub proposed: crate::FxHashMap<NodeId, CanvasRect>,
    parents: crate::FxHashMap<NodeId, NodeId>,
    expanding: FxHashSet<NodeId>,
    pending: crate::FxHashMap<NodeId, usize>,
    ready: Vec<NodeId>,
    fitted: crate::FxHashMap<NodeId, CanvasRect>,
}

pub(super) fn expanded_containers<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    proposed: BTreeMap<NodeId, CanvasRect>,
    containers: &crate::FxHashMap<NodeId, Option<NodeId>>,
    header: Option<f32>,
) -> BTreeMap<NodeId, CanvasRect> {
    let mut scratch = FitScratch::default();
    scratch.proposed.extend(proposed);
    let mut result = BTreeMap::new();
    fit_into(source, view, containers, header, &mut scratch, &mut result);
    result
}

pub(super) fn fit_into<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    containers: &crate::FxHashMap<NodeId, Option<NodeId>>,
    header: Option<f32>,
    scratch: &mut FitScratch,
    result: &mut BTreeMap<NodeId, CanvasRect>,
) {
    let FitScratch {
        proposed,
        parents,
        expanding,
        pending,
        ready,
        fitted,
    } = scratch;
    parents.clear();
    expanding.clear();
    pending.clear();
    ready.clear();
    fitted.clear();
    let policy = source.policy();
    let top = header
        .filter(|h| h.is_finite())
        .unwrap_or_default()
        .max(16.);
    let rest_rect = |id| view.node_rect(source, id);
    let base_rect = |id| proposed.get(&id).copied().or_else(|| rest_rect(id));
    for (&id, &rect) in proposed.iter() {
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
        if base_rect(parent).is_some_and(|frame| {
            fit_container_rect(Some(frame), rect, [16., top, 16., 16.]) == Some(frame)
        }) {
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
    if parents.is_empty() {
        result.clear();
        return;
    }
    for (&child, &parent) in parents.iter() {
        pending.entry(child).or_insert(0_usize);
        *pending.entry(parent).or_insert(0) += 1;
    }
    ready.extend(
        pending
            .iter()
            .filter_map(|(&id, &count)| (count == 0).then_some(id)),
    );
    ready.sort_unstable();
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
    result.retain(|id, _| fitted.contains_key(id));
    for (&id, &rect) in fitted.iter() {
        result.insert(id, rect);
    }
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

#[test]
fn fit_reuses_parent_storage_and_skips_interior_motion() {
    let mut g: crate::Graph = crate::Graph::new();
    let frame = g.add_node(crate::Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(600., 400.)),
        (),
    ));
    let child = g.add_node(
        crate::Node::new("card", CanvasPoint::new(50., 50.), ())
            .with_container(frame)
            .with_expand_container(true),
    );
    let mut view = CanvasView::new();
    view.sync_graph(&g);
    let mut scratch = FitScratch::default();
    let mut out = BTreeMap::new();
    let mut capacity = 0;
    for x in [550., 560., 100.] {
        scratch.proposed.insert(
            child,
            CanvasRect::new(CanvasPoint::new(x, 100.), CanvasSize::new(100., 60.)),
        );
        fit_into(&g, &view, &Default::default(), None, &mut scratch, &mut out);
        if x == 550. {
            capacity = scratch.parents.capacity();
            assert!(capacity > 0);
        }
        assert_eq!(capacity, scratch.parents.capacity());
        assert_eq!(out.is_empty(), x == 100.);
        assert_eq!(scratch.ready.is_empty(), x == 100.);
    }
}
