use std::collections::{BTreeSet, VecDeque};

use rustc_hash::FxHashSet;

use crate::geometry::CanvasPoint;
use crate::ids::NodeId;
use crate::input::{CanvasEffects, PointerSample};
use crate::model::{BranchSide, EdgeLabelPlacement, NodeExtent};
use crate::policy::GraphPolicy;
use crate::profile::GestureSettings;
use crate::store::{GraphChange, GraphSource};
use crate::view::{CanvasView, LiveGeometry, SelectionMode};

use super::drop_zone::evaluate_drop_with_container;
use super::{
    CanvasController, CanvasEvent, ChangeOrigin, DragSubject, DropPreview, InteractionMode,
};

impl CanvasController {
    /// Handles pointer press on a node card with explicit `carry_members` control (`false` when
    /// holding `Alt` to move a single card without its branch descendants or container children).
    #[allow(clippy::too_many_arguments)]
    pub fn on_node_pointer_down_with_carry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        sample: PointerSample,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
        carry_members: bool,
    ) -> CanvasEffects {
        let was_active = !self.is_idle();
        let Some(facts) = source
            .node(node)
            .filter(|_| view.is_node_effectively_visible(node))
        else {
            self.mode = InteractionMode::Idle;
            return CanvasEffects {
                cursor: Some(self.cursor_hint()),
                redraw: was_active,
                ..CanvasEffects::default()
            };
        };
        let Some(start_canvas) = sample.view_pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };

        let mut needs_redraw = was_active;
        let mut events = Vec::new();
        let mut deferred_toggle_deselect = false;
        if policy.node_selectable(&facts) {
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

        self.clear_hover();
        self.mode = InteractionMode::PendingClick {
            display_offsets: Default::default(),
            node,
            start_view: sample.view_pos,
            start_canvas,
            selection_mode,
            deferred_toggle_deselect,
            draggable: view.can_drag_node(policy, &facts),
            carry_members,
        };
        self.track_pointer(sample, view);

        CanvasEffects {
            events,
            cursor: Some(self.cursor_hint()),
            redraw: needs_redraw,
            ..CanvasEffects::default()
        }
    }

    #[must_use]
    pub fn is_external_dragging(&self) -> bool {
        matches!(self.mode, InteractionMode::ExternalDragging { .. })
    }

    /// Keep the payload for re-entry, with no visible preview or auto-pan sample.
    pub fn pause_external_drag(&mut self, entering: Option<String>) -> CanvasEffects {
        let mut effects = self.on_pointer_leave();
        if let Some(payload_id) = entering {
            effects.consumed = true;
            self.mode = InteractionMode::ExternalDragging {
                payload_id,
                drop_preview: None,
            };
        } else if let InteractionMode::ExternalDragging { drop_preview, .. } = &mut self.mode {
            effects.redraw |= drop_preview.take().is_some();
        }
        self.pan_residual = [0.; 2];
        self.last_sample = None;
        effects
    }

    pub fn on_external_drag_enter<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        sample: PointerSample,
        payload_id: String,
        layout: Option<&LiveGeometry>,
    ) -> CanvasEffects {
        if source.policy().is_read_only() {
            return self.reject_read_only();
        }
        let Some(drop_preview) = external_preview(
            source,
            view,
            sample,
            &payload_id,
            self.profile,
            layout,
            None,
        ) else {
            return self.idle_output();
        };
        self.mode = InteractionMode::ExternalDragging {
            payload_id,
            drop_preview: Some(drop_preview),
        };
        self.track_pointer(sample, view);
        CanvasEffects {
            redraw: true,
            needs_tick: self.auto_pan_active(view, sample),
            ..self.idle_output()
        }
    }

    pub fn on_external_drag_move<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        sample: PointerSample,
        layout: Option<&LiveGeometry>,
    ) -> CanvasEffects {
        if source.policy().is_read_only() {
            return self.reject_read_only();
        }
        let InteractionMode::ExternalDragging {
            payload_id,
            drop_preview,
        } = &mut self.mode
        else {
            return self.idle_output();
        };
        let Some(preview) = external_preview(
            source,
            view,
            sample,
            payload_id,
            self.profile,
            layout,
            *drop_preview,
        ) else {
            return self.idle_output();
        };
        let redraw = drop_preview.replace(preview) != Some(preview);
        self.track_pointer(sample, view);
        CanvasEffects {
            redraw,
            needs_tick: self.auto_pan_active(view, sample),
            ..self.idle_output()
        }
    }

    pub fn on_external_drag_drop<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        sample: PointerSample,
        layout: Option<&LiveGeometry>,
    ) -> CanvasEffects {
        if source.policy().is_read_only() {
            return self.reject_read_only();
        }
        let InteractionMode::ExternalDragging {
            payload_id,
            drop_preview,
        } = &mut self.mode
        else {
            return self.idle_output();
        };
        let held = *drop_preview;
        let payload_id = std::mem::take(payload_id);
        self.mode = InteractionMode::Idle;
        self.pan_residual = [0.; 2];
        self.last_sample = None;
        let mut effects = CanvasEffects {
            redraw: true,
            ..self.idle_output()
        };
        if let Some(preview) = external_preview(
            source,
            view,
            sample,
            &payload_id,
            self.profile,
            layout,
            held,
        ) {
            effects.events.push(CanvasEvent::DropRequested {
                drag_delta: CanvasPoint::default(),
                raw_delta: CanvasPoint::default(),
                preview,
                drag_roots: Vec::new(),
                dragging_nodes: Vec::new(),
                external_payload_id: Some(payload_id),
            });
        }
        effects
    }

    pub fn on_external_drag_cancel(&mut self) -> CanvasEffects {
        if self.is_external_dragging() {
            return self.cancel();
        }
        self.idle_output()
    }
}

fn external_preview<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    sample: PointerSample,
    payload_id: &str,
    profile: crate::CanvasProfile,
    layout: Option<&LiveGeometry>,
    held: Option<DropPreview>,
) -> Option<DropPreview> {
    let pos = sample.view_pos.to_canvas_point(view.viewport)?;
    let excluded = FxHashSet::default();
    Some(
        evaluate_drop_with_container(
            source,
            view,
            pos,
            DragSubject::External(payload_id),
            &excluded,
            &excluded,
            profile.drop,
            sample.modifiers,
            view.viewport.zoom,
            super::safe_drop_rect(view, sample.viewport_size, profile.camera.safe_insets),
            layout,
            held,
        )
        .0,
    )
}

pub(super) fn expand_drag_carry<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    policy: &GraphPolicy,
    config: GestureSettings,
    moving_ids: &mut Vec<NodeId>,
) {
    let mut seen: FxHashSet<NodeId> = moving_ids.iter().copied().collect();
    let mut queue: VecDeque<NodeId> = moving_ids.iter().copied().collect();
    let mut visited_containers = FxHashSet::default();
    while let Some(seed) = queue.pop_front() {
        if view.is_container_collapsed(seed) {
            visit_container_subtree(view, seed, &mut visited_containers, |child| {
                if !view.is_node_effectively_visible(child) && seen.insert(child) {
                    moving_ids.push(child);
                    queue.push_back(child);
                }
            });
        }
        if config.carry_container_members && source.node(seed).is_some_and(|n| n.is_container) {
            for child in view.nodes_contained_in(source, seed) {
                if source.node(child).is_some_and(|n| {
                    view.can_drag_node(policy, &n) && n.container.is_none_or(|owner| owner == seed)
                }) && seen.insert(child)
                {
                    moving_ids.push(child);
                    queue.push_back(child);
                }
            }
        }
        if config.carry_branch_subtree {
            for &child in view.hierarchy_children(seed) {
                if source
                    .node(child)
                    .is_some_and(|n| view.can_drag_node(policy, &n))
                    && seen.insert(child)
                {
                    moving_ids.push(child);
                    queue.push_back(child);
                }
            }
        }
    }
}

fn visit_container_subtree(
    view: &CanvasView,
    root: NodeId,
    visited: &mut FxHashSet<NodeId>,
    mut visit: impl FnMut(NodeId),
) {
    if !visited.insert(root) {
        return;
    }
    let mut stack: Vec<_> = view
        .container_children(root)
        .iter()
        .rev()
        .copied()
        .collect();
    while let Some(child) = stack.pop() {
        if visited.insert(child) {
            visit(child);
            stack.extend(view.container_children(child).iter().rev().copied());
        }
    }
}

#[cfg(test)]
#[path = "../../tests/v015/wave23_drag_private.rs"]
mod wave23_drag_private;

pub(super) fn detached_containers<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    primary_nodes: &[NodeId],
    moved_nodes: &FxHashSet<NodeId>,
    delta: CanvasPoint,
    out: &mut crate::FxHashMap<NodeId, Option<NodeId>>,
) {
    out.clear();
    out.extend(
        primary_nodes
            .iter()
            .filter(|&&id| moved_nodes.contains(&id) && !view.locks_node_coordinates(id))
            .filter_map(|&id| {
                let node = source.node(id)?;
                let container = node.container?;
                if node.extent == NodeExtent::Container || moved_nodes.contains(&container) {
                    return None;
                }
                let frame = view.node_rect(source, container)?;
                let final_rect = view.node_rect(source, id)?.translated(delta)?;
                let center = final_rect.center()?;
                let inside = view.container_hit_contains(container, frame, None, center, 0.0);
                (frame.is_positive_finite() && !inside).then_some((id, None))
            }),
    );
}

pub(super) fn assigned_containers<S: GraphSource + ?Sized>(
    source: &S,
    primary_nodes: &[NodeId],
    moving_nodes: &FxHashSet<NodeId>,
    container: Option<NodeId>,
    out: &mut crate::FxHashMap<NodeId, Option<NodeId>>,
) {
    out.clear();
    let Some(container) = container else {
        return;
    };
    out.extend(
        primary_nodes
            .iter()
            .copied()
            .filter(|id| moving_nodes.contains(id))
            .filter_map(|id| {
                let node = source.node(id)?;
                // Keep selected/carried children owned by a frame moving with them.
                (node.container != Some(container)
                    && node
                        .container
                        .is_none_or(|owner| !moving_nodes.contains(&owner)))
                .then_some((id, Some(container)))
            }),
    );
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
    let mut has_selected_ancestor = view.selected_ancestor(&selected);
    if parent.is_some_and(|parent| selected.contains(&parent) || has_selected_ancestor(parent))
        || selected.iter().any(|&id| {
            source
                .node(id)
                .is_some_and(|node| node.branch_summary.is_some())
        })
    {
        primary_nodes.clear();
        return Vec::new();
    }
    let mut dragged: Vec<_> = primary_nodes
        .iter()
        .copied()
        .filter(|&id| Some(id) != parent && (selected.len() < 2 || !has_selected_ancestor(id)))
        .filter_map(|id| source.node(id))
        .collect();
    dragged.sort_unstable_by_key(|node| (node.branch_parent, node.sibling_order, node.id));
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
    if normalize {
        let order_at = |id: &NodeId| source.node(*id).map(|node| node.sibling_order);
        orders = sibling_orders(existing.last().and_then(order_at), None, dragged.len())
            .or_else(|| sibling_orders(None, existing.first().and_then(order_at), dragged.len()));
    }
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
    if source.index_capabilities().node_edges {
        for &nid in moved_nodes {
            source.for_each_node_edge(nid, &mut |eid| {
                candidate_edges.insert(eid);
            });
        }
    } else {
        source.for_each_edge(&mut |edge| {
            if moved_nodes.contains(&edge.source) && moved_nodes.contains(&edge.target) {
                candidate_edges.insert(edge.id);
            }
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
            let next_waypoints = if has_waypoints {
                edge.waypoints
                    .iter()
                    .map(|p| {
                        let shifted = p.offset(delta);
                        shifted.is_finite().then_some(shifted)
                    })
                    .collect::<Option<Vec<_>>>()
            } else {
                None
            };
            changes.push(GraphChange::SetEdgeRoute {
                edge: eid,
                route: next_route,
                waypoints: next_waypoints,
            });
        }
        if edge.has_absolute_extra_label()
            && edge.extra_labels.iter().all(|label| match label.placement {
                EdgeLabelPlacement::CanvasPoint(point) => (point + delta).is_finite(),
                _ => true,
            })
        {
            changes.push(GraphChange::TranslateEdgeExtraLabels { edge: eid, delta });
        }
        if let EdgeLabelPlacement::CanvasPoint(point) = edge.label_placement {
            let shifted = point + delta;
            if shifted.is_finite() && shifted != point {
                changes.push(GraphChange::SetEdgeLabelPlacement {
                    edge: eid,
                    placement: EdgeLabelPlacement::CanvasPoint(shifted),
                });
            }
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use crate::{BranchSummary, CanvasPoint, CanvasView, Graph, GraphChange, GraphStore, Node};

    #[test]
    fn overflowing_extra_label_translation_is_omitted() {
        let mut graph: Graph = Graph::new();
        let [a, b] =
            [0., 100.].map(|x| graph.add_node(Node::new("card", CanvasPoint::new(x, 0.), ())));
        let delta = CanvasPoint::new(f32::MAX, 0.);
        graph.add_edge(
            crate::Edge::between_nodes(a, b).with_extra_label(
                crate::EdgeLabel::new("label")
                    .with_placement(crate::EdgeLabelPlacement::CanvasPoint(delta)),
            ),
        );
        assert!(
            super::shifted_bent_edge_changes(&graph, &[a, b].into_iter().collect(), delta)
                .is_empty()
        );
    }

    #[test]
    fn normalization_stages_new_siblings_beyond_existing_ranges() {
        let mut graph: Graph = Graph::new();
        let card = || Node::new("card", CanvasPoint::default(), ());
        let root = graph.add_node(card());
        let a = graph.add_node(card().with_branch_parent(root, 0));
        let b = graph.add_node(card().with_branch_parent(root, 10));
        let c = graph.add_node(card().with_branch_parent(root, 11));
        graph.add_node(card().with_branch_summary(BranchSummary::new(root, [a, b])));
        let dragged = graph.add_node(card().with_branch_parent(a, 5));
        let mut view = CanvasView::new();
        view.sync_graph(&graph);
        let changes = super::branch_drop_changes(
            &graph,
            &view,
            &mut vec![dragged],
            Some(root),
            [Some(b), Some(c)],
            None,
        );
        assert!(
            matches!(changes.as_slice(),[GraphChange::ReparentBranch{sibling_order,..},GraphChange::ReorderSiblings{..}] if !(0..=11).contains(sibling_order))
        );
        let mut store = GraphStore::new(graph);
        store.apply_changes(&changes).unwrap();
        store.graph().validate().unwrap();
    }
}

#[cfg(test)]
mod unindexed_tests {
    use crate::*;
    struct Source {
        graph: Graph,
        scans: std::cell::Cell<usize>,
    }
    impl GraphSource for Source {
        fn source_id(&self) -> GraphId {
            self.graph.id
        }
        fn revisions(&self) -> Option<GraphRevisions> {
            None
        }
        fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
            self.graph.node(id)
        }
        fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
            self.graph.edge(id)
        }
        fn for_each_node(&self, f: &mut dyn FnMut(NodeFacts<'_>)) {
            self.graph.for_each_node(f)
        }
        fn for_each_edge(&self, f: &mut dyn FnMut(EdgeFacts<'_>)) {
            self.scans.set(self.scans.get() + 1);
            self.graph.for_each_edge(f)
        }
    }

    #[test]
    fn unindexed_drag_scans_once_and_non_clone_source_can_drive_read_only_engine() {
        let mut graph = Graph::new();
        let nodes: Vec<_> = (0..100)
            .map(|i| graph.add_node(Node::new("node", CanvasPoint::new(i as f32 * 200., 0.), ())))
            .collect();
        let route = EdgeRoute::orthogonal().with_center(Some(CanvasPoint::new(180., 50.)));
        graph.add_edge(Edge::between_nodes(nodes[0], nodes[1]).with_route(route));
        let mut source = ReadOnly::new(Source {
            graph,
            scans: Default::default(),
        });
        let changes = super::shifted_bent_edge_changes(
            &source,
            &nodes.into_iter().collect(),
            CanvasPoint::new(10., 0.),
        );
        assert_eq!(source.0.scans.get(), 1);
        assert_eq!(changes.len(), 1);
        let mut engine = CanvasEngine::default();
        let mount = engine.begin_frame(&source, ViewSize::new(600., 500.));
        assert!(
            !engine
                .finish_frame(&source, mount, [])
                .foreground_nodes
                .is_empty()
        );
        assert_eq!(
            engine.command(&mut source, changes),
            ApplyOutcome::Rejected(CommitError::ReadOnly)
        );
        assert_eq!(
            source.paste_clipboard(CanvasPoint::default()),
            PasteOutcome::Rejected(CommitError::ReadOnly)
        );
    }
}
