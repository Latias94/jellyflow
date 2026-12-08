use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rustc_hash::FxHashSet;

use crate::geometry::{CanvasPoint, CanvasRect, ViewPoint, ViewSize};
use crate::ids::NodeId;
use crate::input::ModifiersState;
use crate::model::{
    BranchSide, EdgeAnchor, FloatingStrategy, NodeExtent, NodeSizing, normalized_origin,
};
use crate::policy::GraphPolicy;
use crate::store::{GraphChange, GraphSource, NodeFacts};
use crate::view::{CanvasView, SelectionMode};

#[cfg(doc)]
use super::DropPreview;
use super::snap::auto_pan_velocity;
use super::{
    CanvasController, CanvasEvent, ChangeOrigin, InteractionConfig, InteractionMode,
    InteractionOutput, ToolMode, evaluate_drop_zone, evaluate_drop_zone_with_modifiers,
};

impl CanvasController {
    #[must_use]
    pub fn is_dragging_nodes(&self) -> bool {
        matches!(self.mode, InteractionMode::DraggingNodes { .. })
    }

    #[must_use]
    pub fn drag_delta(&self) -> CanvasPoint {
        match &self.mode {
            InteractionMode::DraggingNodes { delta, .. } => *delta,
            _ => CanvasPoint::default(),
        }
    }

    /// Handles pointer press on a node card's drag surface (selects, raises, and arms drag — or
    /// starts a node-anchored connection when `tool_mode == ToolMode::Connect`).
    pub fn on_node_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        pos: ViewPoint,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        if self.tool_mode == ToolMode::Connect {
            return self.on_node_connect_down(
                source,
                view,
                node,
                EdgeAnchor::Floating(FloatingStrategy::NearestSide),
                self.config.default_node_edge_kind,
                pos,
                policy,
                None,
            );
        }
        let carry = self.config.carry_container_members || self.config.carry_branch_subtree;
        self.on_node_pointer_down_with_carry(source, view, node, pos, selection_mode, policy, carry)
    }

    /// Handles pointer press on a node card with explicit `carry_members` control (`false` when
    /// holding `Alt` to move a single card without its branch descendants or container children).
    #[allow(clippy::too_many_arguments)]
    pub fn on_node_pointer_down_with_carry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        pos: ViewPoint,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
        carry_members: bool,
    ) -> InteractionOutput {
        let was_active = !self.is_idle();
        let Some(facts) = source.node(node) else {
            self.mode = InteractionMode::Idle;
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: was_active,
                ..InteractionOutput::default()
            };
        };
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };

        let mut needs_redraw = was_active;
        let mut events = Vec::new();
        let mut deferred_toggle_deselect = false;
        if policy.node_selectable(&facts) && view.is_node_effectively_visible(node) {
            let before = view.selection.clone();
            let already_selected = view.selection.nodes.contains(&node);
            match selection_mode {
                SelectionMode::Replace => {
                    if !already_selected {
                        view.selection.select_node(node, SelectionMode::Replace);
                    }
                }
                SelectionMode::Add => {
                    if !already_selected {
                        view.selection.select_node(node, SelectionMode::Add);
                    }
                }
                SelectionMode::Toggle => {
                    if already_selected {
                        deferred_toggle_deselect = true;
                    } else {
                        view.selection.select_node(node, SelectionMode::Toggle);
                    }
                }
            }
            if view.selection != before {
                needs_redraw = true;
                events.push(CanvasEvent::SelectionChanged {
                    selection: view.selection.clone(),
                    origin: ChangeOrigin::User,
                });
            }
            if view.bring_to_front(node) {
                needs_redraw = true;
            }
        }

        if policy.node_draggable(&facts) && view.is_node_effectively_visible(node) {
            self.set_hover(None, None, None);
            self.mode = InteractionMode::PendingNodeDrag {
                node,
                start_view: pos,
                start_canvas,
                selection_mode,
                deferred_toggle_deselect,
                carry_members,
                base_topology_rev: source.revisions().map(|r| r.topology),
            };
        } else {
            self.mode = InteractionMode::Idle;
        }

        InteractionOutput {
            events,
            cursor: self.cursor_hint(),
            needs_redraw,
            ..InteractionOutput::default()
        }
    }

    #[must_use]
    pub fn is_external_dragging(&self) -> bool {
        matches!(self.mode, InteractionMode::ExternalDragging { .. })
    }

    /// Begins an external drag-in session over the canvas (e.g. dragging an excerpt from a reader
    /// pane onto the mindmap).
    pub fn on_external_drag_enter<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        payload_id: Option<String>,
    ) -> InteractionOutput {
        let Some(canvas_pos) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let empty = FxHashSet::default();
        let drop_preview =
            evaluate_drop_zone(source, view, canvas_pos, &empty, self.config.drop_zone);
        self.mode = InteractionMode::ExternalDragging {
            payload_id,
            current_view: pos,
            current_canvas: canvas_pos,
            drop_preview,
        };
        InteractionOutput {
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Updates an active external drag-in session and refreshes live [`DropPreview`].
    pub fn on_external_drag_move<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        viewport_size: ViewSize,
    ) -> InteractionOutput {
        self.on_external_drag_move_with_modifiers(
            source,
            view,
            pos,
            viewport_size,
            ModifiersState::default(),
        )
    }

    /// Updates an active external drag-in session with live keyboard `modifiers` (e.g. `Alt` for
    /// [`crate::DropMergeMode::AltOnly`]).
    pub fn on_external_drag_move_with_modifiers<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        viewport_size: ViewSize,
        modifiers: ModifiersState,
    ) -> InteractionOutput {
        let Some(canvas_pos) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        if !matches!(self.mode, InteractionMode::ExternalDragging { .. }) {
            return self.on_external_drag_enter(source, view, pos, None);
        }
        let empty = FxHashSet::default();
        let preview = evaluate_drop_zone_with_modifiers(
            source,
            view,
            canvas_pos,
            &empty,
            self.config.drop_zone,
            modifiers,
        );
        if let InteractionMode::ExternalDragging {
            current_view,
            current_canvas,
            drop_preview,
            ..
        } = &mut self.mode
        {
            *current_view = pos;
            *current_canvas = canvas_pos;
            *drop_preview = preview;
        }
        InteractionOutput {
            cursor: self.cursor_hint(),
            needs_redraw: true,
            needs_tick: !auto_pan_velocity(pos, viewport_size, self.config).is_zero(),
            ..InteractionOutput::default()
        }
    }

    /// Commits an active external drag-in session at `pos`, emitting `CanvasEvent::DropCommitted`.
    pub fn on_external_drag_drop<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
    ) -> InteractionOutput {
        self.on_external_drag_drop_with_modifiers(source, view, pos, ModifiersState::default())
    }

    /// Commits an active external drag-in session at `pos` with live `modifiers`.
    pub fn on_external_drag_drop_with_modifiers<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        pos: ViewPoint,
        modifiers: ModifiersState,
    ) -> InteractionOutput {
        let mode = std::mem::replace(&mut self.mode, InteractionMode::Idle);
        let InteractionMode::ExternalDragging {
            payload_id,
            drop_preview,
            ..
        } = mode
        else {
            return self.idle_output();
        };
        let final_preview = pos
            .to_canvas_point(view.viewport)
            .map(|canvas_pos| {
                let empty = FxHashSet::default();
                evaluate_drop_zone_with_modifiers(
                    source,
                    view,
                    canvas_pos,
                    &empty,
                    self.config.drop_zone,
                    modifiers,
                )
            })
            .unwrap_or(drop_preview);
        InteractionOutput {
            events: vec![CanvasEvent::DropCommitted {
                preview: final_preview,
                dragged_nodes: Vec::new(),
                external_payload_id: payload_id,
            }],
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Cancels an active external drag-in session without committing.
    pub fn on_external_drag_cancel(&mut self) -> InteractionOutput {
        if matches!(self.mode, InteractionMode::ExternalDragging { .. }) {
            self.mode = InteractionMode::Idle;
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }
        self.idle_output()
    }
}

pub(super) fn expand_drag_carry<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    config: InteractionConfig,
    moving_ids: &mut Vec<NodeId>,
) {
    let mut seen: FxHashSet<NodeId> = moving_ids.iter().copied().collect();
    let mut queue: VecDeque<NodeId> = moving_ids.iter().copied().collect();
    while let Some(seed) = queue.pop_front() {
        if config.carry_container_members && source.node(seed).is_some_and(|n| n.is_container) {
            for child in view.nodes_contained_in(source, seed) {
                if seen.insert(child)
                    && source
                        .node(child)
                        .is_some_and(|n| policy.node_draggable(&n))
                {
                    moving_ids.push(child);
                    queue.push_back(child);
                }
            }
        }
        if config.carry_branch_subtree {
            for &child in view.branch_children(Some(seed)) {
                if seen.insert(child)
                    && source
                        .node(child)
                        .is_some_and(|n| policy.node_draggable(&n))
                {
                    moving_ids.push(child);
                    queue.push_back(child);
                }
            }
        }
    }
}

pub(super) fn detached_containers<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    primary_nodes: &[NodeId],
    origins: &[(NodeId, CanvasPoint)],
    moved_nodes: &FxHashSet<NodeId>,
    delta: CanvasPoint,
) -> BTreeMap<NodeId, Option<NodeId>> {
    let primary: FxHashSet<_> = primary_nodes.iter().copied().collect();
    origins
        .iter()
        .filter(|(id, _)| primary.contains(id))
        .filter_map(|&(id, pos)| {
            let node = source.node(id)?;
            let container = node.container?;
            if node.extent == NodeExtent::Container || moved_nodes.contains(&container) {
                return None;
            }
            let frame = view.node_rect(source, container)?;
            let final_rect = drag_node_rect(source, view, &node, pos + delta)?;
            let center = final_rect.center()?;
            (frame.is_positive_finite() && !frame.contains_point(center)).then_some((id, None))
        })
        .collect()
}

fn drag_node_rect<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    node: &NodeFacts<'_>,
    pos: CanvasPoint,
) -> Option<CanvasRect> {
    let size = view.node_rect(source, node.id)?.size;
    let origin = normalized_origin(node.origin);
    let top_left = pos - CanvasPoint::new(size.width * origin.0, size.height * origin.1);
    let rect = CanvasRect::new(top_left, size);
    rect.is_positive_finite().then_some(rect)
}

pub(super) fn expand_container_changes<'a, S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    origins: impl IntoIterator<Item = &'a (NodeId, CanvasPoint)>,
    moved_set: &FxHashSet<NodeId>,
    delta: CanvasPoint,
    container_overrides: &BTreeMap<NodeId, Option<NodeId>>,
) -> Vec<GraphChange> {
    let mut container_union: BTreeMap<NodeId, CanvasRect> = BTreeMap::new();
    for &(id, pos) in origins {
        let Some(facts) = source.node(id) else {
            continue;
        };
        if !facts.expand_container {
            continue;
        }
        let Some(cid) = container_overrides
            .get(&id)
            .copied()
            .unwrap_or(facts.container)
        else {
            continue;
        };
        if moved_set.contains(&cid) {
            continue;
        }
        let Some(child_rect) = drag_node_rect(source, view, &facts, pos + delta) else {
            continue;
        };
        let Some(padded) = child_rect.expand(16.0) else {
            continue;
        };
        container_union
            .entry(cid)
            .and_modify(|acc| {
                *acc = acc.union(padded).unwrap_or(*acc);
            })
            .or_insert(padded);
    }

    let mut changes = Vec::new();
    for (cid, needed) in container_union {
        let Some(cfacts) = source.node(cid) else {
            continue;
        };
        let Some(cur) = view.node_rect(source, cid) else {
            continue;
        };
        let Some(next) = cur.union(needed) else {
            continue;
        };
        if next != cur {
            let origin = normalized_origin(cfacts.origin);
            let next_pos = CanvasPoint::new(
                next.origin.x + next.size.width * origin.0,
                next.origin.y + next.size.height * origin.1,
            );
            if next_pos != cfacts.pos {
                changes.push(GraphChange::MoveNodes(vec![(cid, next_pos)]));
            }
            changes.push(GraphChange::ResizeNode {
                node: cid,
                sizing: NodeSizing::fixed_size(next.size),
            });
        }
    }
    changes
}

pub(super) fn branch_drop_changes<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    primary_nodes: &mut Vec<NodeId>,
    parent: Option<NodeId>,
    [before, after]: [Option<NodeId>; 2],
    side: Option<BranchSide>,
) -> Vec<GraphChange> {
    let selected: FxHashSet<_> = primary_nodes.iter().copied().collect();
    let mut dragged: Vec<_> = primary_nodes
        .iter()
        .copied()
        .filter(|&id| {
            Some(id) != parent
                && (selected.len() < 2
                    || !view.ancestors(id).iter().any(|id| selected.contains(id)))
        })
        .filter_map(|id| source.node(id))
        .collect();
    dragged.sort_by_key(|node| (node.branch_parent, node.sibling_order, node.id));
    primary_nodes.clear();
    primary_nodes.extend(dragged.iter().map(|node| node.id));
    if dragged.is_empty() {
        return Vec::new();
    }

    let dragged_ids: FxHashSet<_> = primary_nodes.iter().copied().collect();
    let existing: Vec<_> = view
        .branch_children(parent)
        .iter()
        .copied()
        .filter(|&id| {
            source
                .node(id)
                .is_some_and(|node| node.branch_parent == parent)
        })
        .collect();
    let mut ordered_nodes: Vec<_> = existing
        .iter()
        .copied()
        .filter(|id| !dragged_ids.contains(id))
        .collect();
    let index = after
        .and_then(|id| ordered_nodes.iter().position(|&sibling| sibling == id))
        .or_else(|| {
            before.and_then(|id| {
                ordered_nodes
                    .iter()
                    .position(|&sibling| sibling == id)
                    .map(|index| index + 1)
            })
        })
        .unwrap_or(ordered_nodes.len());
    let same_order = ordered_nodes[..index]
        .iter()
        .chain(primary_nodes.iter())
        .chain(&ordered_nodes[index..])
        .eq(&existing);
    let mut orders = if same_order {
        None
    } else {
        let order_at = |index| {
            ordered_nodes
                .get(index)
                .and_then(|&id| source.node(id))
                .map(|node| node.sibling_order)
        };
        let before = index.checked_sub(1).and_then(order_at);
        sibling_orders(before, order_at(index), dragged.len())
    };
    let normalize = !same_order && orders.is_none();
    let mut changes = Vec::new();
    for node in dragged {
        let sibling_order = orders
            .as_mut()
            .and_then(Iterator::next)
            .unwrap_or(node.sibling_order);
        if node.branch_parent != parent
            || node.sibling_order != sibling_order
            || side.is_some_and(|side| node.branch_side != side)
        {
            changes.push(GraphChange::ReparentBranch {
                node: node.id,
                parent,
                sibling_order,
                side,
            });
        }
    }
    if normalize {
        ordered_nodes.splice(index..index, primary_nodes.iter().copied());
        changes.push(GraphChange::ReorderSiblings {
            parent,
            ordered_nodes,
        });
    }
    changes
}

fn sibling_orders(
    before: Option<i64>,
    after: Option<i64>,
    count: usize,
) -> Option<impl Iterator<Item = i64>> {
    let count = count as i128;
    let (first, step) = match (before.map(i128::from), after.map(i128::from)) {
        (Some(lower), Some(upper)) => {
            let step = (upper - lower) / (count + 1);
            if step < 1 {
                return None;
            }
            ((lower + upper - (count - 1) * step) / 2, step)
        }
        (Some(lower), None) => {
            let step = ((i128::from(i64::MAX) - lower) / count).min(10);
            (lower + step, step)
        }
        (None, Some(upper)) => {
            let step = ((upper - i128::from(i64::MIN)) / count).min(10);
            (upper - count * step, step)
        }
        (None, None) => (0, 10),
    };
    if step < 1 {
        return None;
    }
    i64::try_from(first).ok()?;
    i64::try_from(first + (count - 1) * step).ok()?;
    Some((0..count).map(move |index| (first + index * step) as i64))
}

pub(super) fn shifted_bent_edge_changes<S: GraphSource + ?Sized>(
    source: &S,
    moved_nodes: &FxHashSet<NodeId>,
    delta: CanvasPoint,
) -> Vec<GraphChange> {
    if moved_nodes.is_empty() || (delta.x == 0.0 && delta.y == 0.0) {
        return Vec::new();
    }
    let mut candidate_edges = BTreeSet::new();
    for &nid in moved_nodes {
        source.for_each_node_edge(nid, &mut |eid| {
            candidate_edges.insert(eid);
        });
    }
    let mut changes = Vec::new();
    for eid in candidate_edges {
        let Some(edge) = source.edge(eid) else {
            continue;
        };
        if !moved_nodes.contains(&edge.source) || !moved_nodes.contains(&edge.target) {
            continue;
        }
        let next_center = edge.route.center().and_then(|c| {
            let s = c.offset(delta);
            s.is_finite().then_some(s)
        });
        let has_waypoints = !edge.waypoints.is_empty();
        if next_center.is_some() || has_waypoints {
            let next_route = if let Some(c) = next_center {
                edge.route.with_center(Some(c))
            } else {
                edge.route
            };
            let next_waypoints = has_waypoints.then(|| {
                edge.waypoints
                    .iter()
                    .map(|p| p.offset(delta))
                    .filter(|p| p.is_finite())
                    .collect()
            });
            changes.push(GraphChange::SetEdgeRoute {
                edge: eid,
                route: next_route,
                waypoints: next_waypoints,
            });
        }
    }
    changes
}
