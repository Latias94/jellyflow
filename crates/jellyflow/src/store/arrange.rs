use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};

use crate::model::normalized_origin;
use crate::{
    AxisSize, CanvasPoint, CanvasRect, CanvasSize, CanvasView, EdgeFacts, EdgeLabelPlacement,
    GestureSettings, GraphPolicy, Node, NodeExtent, NodeId, NodeSizing, fit_container_rect,
};

use super::{
    ChangeBatch, DocumentStamp, GraphChange, GraphSource, GraphStore, NodeFacts, StoreError,
};

/// The corresponding edges or centers of the selected bounding boxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AlignAxis {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DistributeAxis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MatchSizeAxis {
    Width,
    Height,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MatchSizeTarget {
    Max,
    Min,
    Reference(NodeId),
}

/// Padding in left, top, right, bottom order, in canvas units.
pub type ContainerPadding = [f32; 4];

#[must_use]
pub const fn container_padding_ltrb(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
) -> ContainerPadding {
    [left, top, right, bottom]
}

#[must_use]
pub const fn container_padding_trbl(
    top: f32,
    right: f32,
    bottom: f32,
    left: f32,
) -> ContainerPadding {
    container_padding_ltrb(left, top, right, bottom)
}

#[must_use]
pub const fn container_padding_all(value: f32) -> ContainerPadding {
    [value; 4]
}

/// Geometry and direct members of a container to be created by the host.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct GroupContainerPlan {
    pub bounds: CanvasRect,
    pub z_index: i32,
    pub parent_container: Option<NodeId>,
    pub members: Vec<NodeId>,
}

impl GroupContainerPlan {
    #[must_use]
    pub fn new(
        bounds: CanvasRect,
        z_index: i32,
        parent_container: Option<NodeId>,
        members: Vec<NodeId>,
    ) -> Self {
        Self {
            bounds,
            z_index,
            parent_container,
            members,
        }
    }

    /// Attach the planned members after the host creates the container.
    pub fn into_attach_batch(&self, container_id: NodeId, stamp: DocumentStamp) -> ChangeBatch {
        ChangeBatch::new(
            self.members
                .iter()
                .map(|&node| GraphChange::SetContainer {
                    node,
                    container: Some(container_id),
                })
                .collect(),
        )
        .with_geometry_stamp(stamp)
    }
}

/// Aligns eligible nodes to an edge or center of the selection bounds.
pub fn plan_align_nodes<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    nodes: impl IntoIterator<Item = impl Borrow<NodeId>>,
    axis: AlignAxis,
) -> Option<ChangeBatch> {
    let nodes = movable_roots(source, view, policy, nodes);
    if nodes.len() < 2 {
        return None;
    }
    let horizontal = matches!(
        axis,
        AlignAxis::Left | AlignAxis::CenterX | AlignAxis::Right
    );
    let (lo, hi) = nodes
        .values()
        .map(|(_, rect)| {
            let (start, width) = axis_span(*rect, horizontal);
            (start, start + width)
        })
        .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))?;
    let target = match axis {
        AlignAxis::Left | AlignAxis::Top => lo,
        AlignAxis::CenterX | AlignAxis::CenterY => (lo + hi) * 0.5,
        AlignAxis::Right | AlignAxis::Bottom => hi,
    };
    let moves = nodes.iter().map(|(&id, (_, rect))| {
        let (start, width) = axis_span(*rect, horizontal);
        let value = match axis {
            AlignAxis::Left | AlignAxis::Top => start,
            AlignAxis::CenterX | AlignAxis::CenterY => start + width * 0.5,
            AlignAxis::Right | AlignAxis::Bottom => start + width,
        };
        (id, axis_delta(target - value, horizontal))
    });
    plan_translations(source, view, policy, moves)
}

/// Distributes bounding boxes with equal net gaps, keeping both ends anchored.
pub fn plan_distribute_nodes<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    nodes: impl IntoIterator<Item = impl Borrow<NodeId>>,
    axis: DistributeAxis,
) -> Option<ChangeBatch> {
    let horizontal = axis == DistributeAxis::Horizontal;
    let mut spans: Vec<_> = movable_roots(source, view, policy, nodes)
        .into_iter()
        .map(|(id, (_, rect))| {
            let (start, width) = axis_span(rect, horizontal);
            (id, start, width)
        })
        .collect();
    if spans.len() < 3 {
        return None;
    }
    spans.sort_unstable_by(|a, b| {
        if a.1 == b.1 {
            a.0.cmp(&b.0)
        } else {
            a.1.total_cmp(&b.1)
        }
    });
    let first = spans.first()?;
    let last = spans.last()?;
    let gap = (last.1 + last.2 - first.1 - spans.iter().map(|s| s.2).sum::<f64>())
        / (spans.len() - 1) as f64;
    let mut cursor = first.1 + first.2 + gap;
    let moves = spans[1..spans.len() - 1].iter().map(|&(id, start, width)| {
        let delta = cursor - start;
        cursor += width + gap;
        (id, axis_delta(delta, horizontal))
    });
    plan_translations(source, view, policy, moves)
}

/// Keeps each top-left fixed unless projection locks the node to its anchor.
pub fn plan_match_size<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    nodes: impl IntoIterator<Item = impl Borrow<NodeId>>,
    axis: MatchSizeAxis,
    target: MatchSizeTarget,
) -> Option<ChangeBatch> {
    let nodes = eligible(source, view, policy, nodes, |policy, facts| {
        view.can_resize_node(policy, facts)
            && !view.is_container_collapsed(facts.id)
            && !view.is_collapsed(facts.id)
    });
    if nodes.is_empty() || (nodes.len() < 2 && !matches!(target, MatchSizeTarget::Reference(_))) {
        return None;
    }
    let sizes = nodes.values().map(|(_, rect)| rect.size);
    let size =
        match target {
            MatchSizeTarget::Max => sizes
                .reduce(|a, b| CanvasSize::new(a.width.max(b.width), a.height.max(b.height)))?,
            MatchSizeTarget::Min => sizes
                .reduce(|a, b| CanvasSize::new(a.width.min(b.width), a.height.min(b.height)))?,
            MatchSizeTarget::Reference(id) => {
                if source.node(id)?.hidden || !view.is_node_effectively_visible(id) {
                    return None;
                }
                view.node_rect(source, id)?.size
            }
        };
    let min = GestureSettings::default().min_node_size;
    let mut rects = BTreeMap::new();
    let mut sizings = BTreeMap::new();
    for (id, (facts, rect)) in nodes {
        if target == MatchSizeTarget::Reference(id) {
            continue;
        }
        let extent = match facts.extent {
            NodeExtent::Unbounded => None,
            NodeExtent::Rect(bounds) => Some(bounds),
            NodeExtent::Container => facts
                .container
                .filter(|&id| {
                    !(facts.expand_container && container_is_growable(source, view, policy, id))
                })
                .and_then(|id| view.expanded_node_rect(id)),
        };
        let origin = normalized_origin(facts.origin);
        let fixed = if view.locks_node_coordinates(id) {
            Some(view.view_resting_pos(id)?)
        } else {
            None
        };
        if extent.is_some_and(|bounds| !bounds.contains_point(fixed.unwrap_or(rect.origin))) {
            continue;
        }
        let mut next_size = rect.size;
        let mut sizing = facts.sizing;
        if axis != MatchSizeAxis::Height {
            next_size.width = matched_extent(
                sizing.width,
                rect.size.width,
                size.width,
                min.width,
                extent.map(|r| {
                    fixed.map_or_else(
                        || r.right() - rect.left(),
                        |p| anchored_limit(p.x, origin.0, r.left(), r.right()),
                    )
                }),
            );
            if rect.size.width != next_size.width {
                sizing.width = AxisSize::fixed(next_size.width);
            }
        }
        if axis != MatchSizeAxis::Width {
            next_size.height = matched_extent(
                sizing.height,
                rect.size.height,
                size.height,
                min.height,
                extent.map(|r| {
                    fixed.map_or_else(
                        || r.bottom() - rect.top(),
                        |p| anchored_limit(p.y, origin.1, r.top(), r.bottom()),
                    )
                }),
            );
            if rect.size.height != next_size.height {
                sizing.height = AxisSize::fixed(next_size.height);
            }
        }
        if next_size != rect.size {
            let next = if let Some(pos) = fixed {
                let anchored = crate::node_bounds_checked(pos, next_size, origin)?;
                if extent.is_some_and(|bounds| !bounds.contains_rect(anchored)) {
                    continue;
                }
                anchored
            } else {
                CanvasRect::new(rect.origin, next_size)
            };
            rects.insert(id, next);
            sizings.insert(id, sizing);
        }
    }
    layout_batch(source, view, policy, rects, &sizings, BTreeMap::new())
}

/// Plans a frame around selected members. Nested selected members keep their existing owner.
pub fn plan_group_into_container<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    nodes: impl IntoIterator<Item = impl Borrow<NodeId>>,
    padding: ContainerPadding,
) -> Option<GroupContainerPlan> {
    let nodes = movable_roots(source, view, policy, nodes);
    let (first, first_rect) = nodes.values().next()?;
    let mut bounds = *first_rect;
    let mut parent_container = first.container;
    let mut z_index = first.z_index;
    for (node, rect) in nodes.values().skip(1) {
        bounds = bounds.union(*rect)?;
        if parent_container != node.container {
            parent_container = None;
        }
        z_index = z_index.min(node.z_index);
    }
    Some(GroupContainerPlan {
        bounds: fit_container_rect(None, bounds, padding)?,
        parent_container,
        z_index: z_index.saturating_sub(1),
        members: nodes.into_keys().collect(),
    })
}

/// The frame to remove and its direct members to promote in one atomic change.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UngroupContainerPlan {
    pub container: NodeId,
    pub parent_container: Option<NodeId>,
    pub members: Vec<NodeId>,
}

impl UngroupContainerPlan {
    #[must_use]
    pub fn new(container: NodeId, parent_container: Option<NodeId>, members: Vec<NodeId>) -> Self {
        Self {
            container,
            parent_container,
            members,
        }
    }

    #[must_use]
    pub fn into_change_batch(&self, stamp: DocumentStamp) -> ChangeBatch {
        ChangeBatch::new(vec![GraphChange::UngroupContainer {
            container: self.container,
        }])
        .with_geometry_stamp(stamp)
    }
}

/// Elevates direct members to their grandparent container and deletes the selected frame.
pub fn plan_ungroup_container<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    container: NodeId,
) -> Option<ChangeBatch> {
    plan_ungroup_container_details(source, view, policy, container)
        .map(|plan| plan.into_change_batch(DocumentStamp::of(source)))
}

/// Resolves the destination and sorted direct members for controlled stores.
pub fn plan_ungroup_container_details<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    container: NodeId,
) -> Option<UngroupContainerPlan> {
    if !arrange_view_is_current(source, view) {
        return None;
    }
    let facts = source.node(container)?;
    if !facts.is_container
        || !view.is_node_effectively_visible(container)
        || !policy.node_deletable(&facts)
        || !source.policy().node_deletable(&facts)
    {
        return None;
    }
    let mut members = Vec::new();
    source.for_each_container_child(container, &mut |id| members.push(id));
    members.sort_unstable();
    Some(UngroupContainerPlan::new(
        container,
        facts.container,
        members,
    ))
}

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Promotes direct members and removes their container in one undoable transaction.
    pub fn ungroup_container(
        &mut self,
        container: NodeId,
    ) -> Result<crate::ChangeReceipt, crate::CommitError> {
        match self.try_transaction_receipt(|tx| tx.ungroup_container(container))? {
            crate::ApplyOutcome::Applied(receipt) => Ok(receipt),
            crate::ApplyOutcome::Rejected(error) => Err(error),
            crate::ApplyOutcome::Noop => Err(crate::CommitError::NotDeletable(container)),
        }
    }

    /// Creates the host's frame and assigns its geometry and members in one undoable edit.
    pub fn group_into_container(
        &mut self,
        view: &CanvasView,
        nodes: impl IntoIterator<Item = impl Borrow<NodeId>>,
        padding: ContainerPadding,
        make_container: impl FnOnce(&GroupContainerPlan) -> Node<N>,
    ) -> Result<Option<NodeId>, StoreError> {
        let Some(plan) = plan_group_into_container(self, view, &self.policy, nodes, padding) else {
            return Ok(None);
        };
        let mut container = make_container(&plan);
        container.pos = anchor(plan.bounds, normalized_origin(container.origin));
        container.sizing = NodeSizing::fixed_size(plan.bounds.size);
        container.z_index = plan.z_index;
        container.container = plan.parent_container;
        container.is_container = true;
        self.transaction(|tx| {
            let id = tx.add_node_with_ports(container, [])?;
            for member in plan.members {
                tx.set_container(member, Some(id))?;
            }
            Ok(Some(id))
        })
    }
}

fn arrange_view_is_current<S: GraphSource + ?Sized>(source: &S, view: &CanvasView) -> bool {
    if source.revisions().is_some() {
        view.is_spatially_synced_with(source)
    } else {
        view.spatial_state_matches(source)
    }
}

type Nodes<'a> = BTreeMap<NodeId, (NodeFacts<'a>, CanvasRect)>;

fn eligible<'a, S: GraphSource + ?Sized>(
    source: &'a S,
    view: &CanvasView,
    policy: &GraphPolicy,
    nodes: impl IntoIterator<Item = impl Borrow<NodeId>>,
    permits: impl Fn(&GraphPolicy, &NodeFacts<'_>) -> bool,
) -> Nodes<'a> {
    if policy.is_read_only()
        || source.policy().is_read_only()
        || !arrange_view_is_current(source, view)
    {
        return BTreeMap::new();
    }
    nodes
        .into_iter()
        .filter_map(|id| {
            let id = *id.borrow();
            let facts = source.node(id)?;
            let rect = view.node_rect(source, id)?;
            (!facts.hidden
                && view.is_node_effectively_visible(id)
                && permits(policy, &facts)
                && rect.is_positive_finite())
            .then_some((id, (facts, rect)))
        })
        .collect()
}

fn movable_roots<'a, S: GraphSource + ?Sized>(
    source: &'a S,
    view: &CanvasView,
    policy: &GraphPolicy,
    nodes: impl IntoIterator<Item = impl Borrow<NodeId>>,
) -> Nodes<'a> {
    let mut nodes = eligible(source, view, policy, nodes, |policy, node| {
        policy.node_draggable(node) && !view.locks_node_coordinates(node.id)
    });
    let owned: Vec<_> = nodes
        .keys()
        .copied()
        .filter(|&id| {
            view.container_ancestors(id)
                .iter()
                .any(|parent| nodes.contains_key(parent))
        })
        .collect();
    for id in owned {
        nodes.remove(&id);
    }
    nodes
}

fn axis_span(rect: CanvasRect, horizontal: bool) -> (f64, f64) {
    if horizontal {
        (f64::from(rect.left()), f64::from(rect.size.width))
    } else {
        (f64::from(rect.top()), f64::from(rect.size.height))
    }
}

fn axis_delta(delta: f64, horizontal: bool) -> CanvasPoint {
    if horizontal {
        CanvasPoint::new(delta as f32, 0.0)
    } else {
        CanvasPoint::new(0.0, delta as f32)
    }
}

/// Policy minima prevent further shrinking without enlarging already smaller cards.
pub(crate) fn effective_min_len(current_len: f32, policy_min: f32) -> f32 {
    policy_min.min(current_len)
}

// The two fractions of the length must fit on opposite sides of the anchor.
fn anchored_limit(pos: f32, origin: f32, lo: f32, hi: f32) -> f32 {
    let pos = f64::from(pos);
    let origin = f64::from(origin);
    let mut limit = f64::INFINITY;
    if origin > 0.0 {
        limit = (pos - f64::from(lo)) / origin;
    }
    if origin < 1.0 {
        limit = limit.min((f64::from(hi) - pos) / (1.0 - origin));
    }
    // Match node_bounds: the near edge is narrowed before adding the length.
    let mut length = limit as f32;
    for _ in 0..8 {
        let start = (pos - f64::from(length) * origin) as f32;
        if f64::from(length) <= limit && start >= lo && start + length <= hi {
            break;
        }
        if length <= 0.0 {
            break;
        }
        length = length.next_down();
    }
    length
}

fn matched_extent(
    axis: AxisSize,
    current: f32,
    target: f32,
    minimum: f32,
    available: Option<f32>,
) -> f32 {
    let target = target
        .max(effective_min_len(current, minimum))
        .min(available.unwrap_or(f32::INFINITY));
    let length = match axis {
        AxisSize::Range { .. } => axis.resolve(Some(target), target),
        _ => target,
    };
    if length <= 0.0 || available.is_some_and(|max| length > max) {
        current
    } else {
        length
    }
}

fn anchor(rect: CanvasRect, origin: (f32, f32)) -> CanvasPoint {
    CanvasPoint::new(
        (f64::from(rect.left()) + f64::from(rect.size.width) * f64::from(origin.0)) as f32,
        (f64::from(rect.top()) + f64::from(rect.size.height) * f64::from(origin.1)) as f32,
    )
}

pub(crate) fn container_is_growable<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    id: NodeId,
) -> bool {
    !view.locks_node_coordinates(id)
        && !view.is_container_collapsed(id)
        && view.is_node_effectively_visible(id)
        && source.node(id).is_some_and(|facts| {
            facts.is_container && policy.node_draggable(&facts) && policy.node_resizable(&facts)
        })
}

fn plan_translations<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    moves: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
) -> Option<ChangeBatch> {
    let mut rects = BTreeMap::new();
    let mut translations = BTreeMap::new();
    for (root, requested) in moves {
        let zero = CanvasPoint::default();
        if requested == zero || view.locks_node_coordinates(root) {
            continue;
        }
        let mut members = BTreeSet::from([root]);
        let mut folded = BTreeSet::new();
        for id in std::iter::once(root).chain(view.container_descendants(root)) {
            if view.locks_node_coordinates(id) {
                continue;
            }
            let under_fold = view
                .container_ancestors(id)
                .iter()
                .any(|id| folded.contains(id));
            if under_fold
                || (view.is_node_effectively_visible(id)
                    && source.node(id).is_some_and(|n| policy.node_draggable(&n)))
            {
                members.insert(id);
                if view.is_container_collapsed(id) {
                    folded.insert(id);
                }
            }
        }
        let mut min = [f64::NEG_INFINITY; 2];
        let mut max = [f64::INFINITY; 2];
        for &id in &members {
            let node = source.node(id)?;
            let extent = match node.extent {
                NodeExtent::Unbounded => None,
                NodeExtent::Rect(rect) => Some(rect),
                NodeExtent::Container => node
                    .container
                    .filter(|parent| {
                        !(members.contains(parent)
                            || node.expand_container
                                && container_is_growable(source, view, policy, *parent))
                    })
                    .and_then(|parent| view.expanded_node_rect(parent)),
            };
            if let Some(extent) = extent {
                let rect = view.node_rect(source, id)?;
                for (axis, horizontal) in [true, false].into_iter().enumerate() {
                    let (start, size) = axis_span(rect, horizontal);
                    let (lo, available) = axis_span(extent, horizontal);
                    min[axis] = min[axis].max(lo - start);
                    max[axis] = max[axis].min(lo - start + (available - size).max(0.0));
                }
            }
        }
        let clamp = |delta: f32, axis: usize| {
            let lo = min[axis];
            let hi = max[axis];
            if lo > hi {
                return 0.0;
            }
            let rounded = f64::from(delta).clamp(lo, hi) as f32;
            // Round into the feasible interval if narrowing the bound to f32 crossed it.
            let bounded = if f64::from(rounded) < lo {
                rounded.next_up()
            } else if f64::from(rounded) > hi {
                rounded.next_down()
            } else {
                rounded
            };
            if (lo..=hi).contains(&f64::from(bounded)) {
                bounded
            } else {
                0.0
            }
        };
        let delta = CanvasPoint::new(clamp(requested.x, 0), clamp(requested.y, 1));
        if delta == zero {
            continue;
        }
        for id in members {
            let rect = view.node_rect(source, id)?.translated(delta)?;
            rects.insert(id, rect);
            translations.insert(id, delta);
        }
    }
    layout_batch(source, view, policy, rects, &BTreeMap::new(), translations)
}

fn layout_batch<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    mut rects: BTreeMap<NodeId, CanvasRect>,
    sizings: &BTreeMap<NodeId, NodeSizing>,
    mut translations: BTreeMap<NodeId, CanvasPoint>,
) -> Option<ChangeBatch> {
    // Grow inner frames before their parents so the outer frame sees the final inner bounds.
    let mut parents = BTreeMap::new();
    for &id in rects.keys() {
        let node = source.node(id)?;
        if !node.expand_container {
            continue;
        }
        if let Some(parent) = node.container
            && translations
                .get(&id)
                .is_some_and(|delta| Some(delta) == translations.get(&parent))
        {
            continue;
        }
        let mut child = id;
        for parent in view.container_ancestors(id) {
            if !container_is_growable(source, view, policy, parent) || parents.contains_key(&child)
            {
                break;
            }
            parents.insert(child, parent);
            child = parent;
        }
    }
    let mut grow: Vec<_> = parents
        .into_iter()
        .map(|(child, parent)| (view.container_ancestors(child).len(), child, parent))
        .collect();
    grow.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut expanded = BTreeSet::new();
    for (_, child, parent) in grow {
        let Some(&member) = rects.get(&child) else {
            continue;
        };
        let frame = rects
            .get(&parent)
            .copied()
            .or_else(|| view.node_rect(source, parent))?;
        let fitted = fit_container_rect(Some(frame), member, [16.0; 4])?;
        if fitted != frame {
            expanded.insert(parent);
            translations.remove(&parent);
            rects.insert(parent, fitted);
        }
    }

    let mut changes = Vec::new();
    let mut moves = Vec::new();
    let mut resizes = Vec::new();
    let mut actual_deltas = BTreeMap::new();
    for (id, rect) in rects {
        if !rect.is_positive_finite() {
            return None;
        }
        let facts = source.node(id)?;
        let origin = normalized_origin(facts.origin);
        let old = view.node_rect(source, id)?;
        let delta = translations
            .get(&id)
            .copied()
            .unwrap_or_else(|| anchor(rect, origin) - anchor(old, origin));
        let pos = if view.locks_node_coordinates(id) {
            facts.pos
        } else {
            facts.pos + delta
        };
        let sizing = if expanded.contains(&id) {
            NodeSizing::fixed_size(rect.size)
        } else {
            sizings.get(&id).copied().unwrap_or(facts.sizing)
        };
        if !sizing.fits_at(pos, origin) {
            return None;
        }
        if pos != facts.pos {
            moves.push((id, pos));
            actual_deltas.insert(id, pos - facts.pos);
        }
        if sizing != facts.sizing {
            let resize = GraphChange::ResizeNode { node: id, sizing };
            if facts.sizing.fits_at(pos, origin) {
                resizes.push(resize);
            } else if sizing.fits_at(facts.pos, origin) {
                changes.push(resize);
            } else {
                return None;
            }
        }
    }
    if !moves.is_empty() {
        changes.push(GraphChange::MoveNodes(moves));
    }
    changes.extend(resizes);
    shift_edges(source, &actual_deltas, &mut changes);
    (!changes.is_empty())
        .then(|| ChangeBatch::new(changes).with_geometry_stamp(DocumentStamp::of(source)))
}

fn shift_edges<S: GraphSource + ?Sized>(
    source: &S,
    deltas: &BTreeMap<NodeId, CanvasPoint>,
    changes: &mut Vec<GraphChange>,
) {
    let mut shift = |edge: EdgeFacts<'_>| {
        let Some(&delta) = deltas.get(&edge.source) else {
            return;
        };
        if deltas.get(&edge.target) != Some(&delta) {
            return;
        }
        let center = edge
            .route
            .center()
            .map(|point| point + delta)
            .filter(|p| p.is_finite());
        let route = center.map_or(edge.route, |point| edge.route.with_center(Some(point)));
        let waypoints: Vec<_> = edge.waypoints.iter().map(|point| *point + delta).collect();
        let waypoints = (waypoints.as_slice() != edge.waypoints.as_ref()
            && waypoints.iter().all(|point| point.is_finite()))
        .then_some(waypoints);
        if route != edge.route || waypoints.is_some() {
            changes.push(GraphChange::SetEdgeRoute {
                edge: edge.id,
                route,
                waypoints,
            });
        }
        if let EdgeLabelPlacement::CanvasPoint(point) = edge.label_placement {
            let shifted = point + delta;
            if shifted.is_finite() && shifted != point {
                changes.push(GraphChange::SetEdgeLabelPlacement {
                    edge: edge.id,
                    placement: EdgeLabelPlacement::CanvasPoint(shifted),
                });
            }
        }
        if edge.has_absolute_extra_label()
            && edge.extra_labels.iter().all(|label| match label.placement {
                EdgeLabelPlacement::CanvasPoint(point) => (point + delta).is_finite(),
                _ => true,
            })
        {
            changes.push(GraphChange::TranslateEdgeExtraLabels {
                edge: edge.id,
                delta,
            });
        }
    };
    if deltas.is_empty() {
        return;
    }
    if source.index_capabilities().node_edges {
        let mut edges = BTreeSet::new();
        for &node in deltas.keys() {
            source.for_each_node_edge(node, &mut |edge| {
                edges.insert(edge);
            });
        }
        for edge in edges.into_iter().filter_map(|id| source.edge(id)) {
            shift(edge);
        }
    } else {
        let mut edges = Vec::new();
        source.for_each_edge(&mut |edge| {
            if deltas.contains_key(&edge.source) && deltas.contains_key(&edge.target) {
                edges.push(edge.id);
            }
        });
        edges.sort_unstable();
        for edge in edges.into_iter().filter_map(|id| source.edge(id)) {
            shift(edge);
        }
    }
}
