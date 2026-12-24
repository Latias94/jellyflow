use rustc_hash::FxHashMap;
use std::collections::BTreeSet;

use crate::ids::{EdgeId, NodeId};
use crate::model::{BranchSide, Edge, EdgeLabelPlacement, Graph, Node, Port};
use crate::policy::{
    ConnectionDecision, ConnectionEndpoint, ConnectionValidator, evaluate_connection,
};

use super::{GraphIndex, GraphStore, UndoOp};
use crate::GraphDelta;
use crate::store::delta::{PayloadEq, TransactionDiff};

pub(super) struct GuardedReplay<N, E, P> {
    pub index: GraphIndex,
    pub op: UndoOp<N, E, P>,
    pub delta: GraphDelta,
    pub content: crate::store::ContentDelta,
}

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    pub(super) fn prepare_guarded(
        &self,
        op: &UndoOp<N, E, P>,
        undo: bool,
    ) -> Option<GuardedReplay<N, E, P>> {
        // A batch can temporarily detach a summary or transfer a port before reconnecting
        // its edges. Only publish after validating the complete staged graph.
        let mut staged = Staged {
            graph: self.graph.clone(),
            live: &self.graph,
            links: LinkChanges::collect(op),
            ops: Vec::new(),
            gate: StagedPolicyGate::default(),
            eq: self.payload_eq.as_ref(),
        };
        staged.replay(op, undo)?;
        let TransactionDiff {
            delta,
            revisions,
            content,
            ..
        } = TransactionDiff::from_undo_ops(&staged.graph, &staged.ops, staged.eq);
        if revisions.is_empty() || staged.graph.validate().is_err() {
            return None;
        }
        staged.gate.validate(self, &staged.graph)?;
        let index = GraphIndex::rebuild(&staged.graph);
        Some(GuardedReplay {
            index,
            op: UndoOp::Batch {
                ops: staged.ops,
                revisions,
            },
            delta,
            content,
        })
    }
}

/// Check restored connections once their endpoints and all other batch edits are final.
#[derive(Default)]
struct StagedPolicyGate {
    edges: BTreeSet<EdgeId>,
}

impl StagedPolicyGate {
    fn validate<N, E, P>(&self, store: &GraphStore<N, E, P>, graph: &Graph<N, E, P>) -> Option<()> {
        let custom = store
            .validator
            .as_ref()
            .map(|v| move |from, to, kind| v(graph, from, to, kind));
        for edge in self.edges.iter().filter_map(|id| graph.edges.get(id)) {
            let from = ConnectionEndpoint::new(edge.source, edge.source_anchor);
            let to = ConnectionEndpoint::new(edge.target, edge.target_anchor);
            let decision = evaluate_connection(
                graph,
                &store.policy,
                from,
                to,
                edge.kind,
                Some(edge.id),
                custom.as_ref().map(|f| f as ConnectionValidator<'_>),
            );
            // Replay must neither evict other connections nor reverse the stored direction.
            if !matches!(decision, ConnectionDecision::Allowed { source, target, replaced_edges, .. }
                if source == from && target == to && replaced_edges.is_empty())
            {
                return None;
            }
        }
        Some(())
    }
}

// Normal replay needs intermediate detachments to maintain incidence indexes.
// Guarded replay owns only net edits. If the live link still matches, replay the
// entire chain so the replacement history entry can also be replayed normally.
#[derive(Default)]
struct LinkChanges {
    parents: FxHashMap<NodeId, (Option<NodeId>, Option<NodeId>)>,
    containers: FxHashMap<NodeId, (Option<NodeId>, Option<NodeId>)>,
    sources: FxHashMap<EdgeId, (ConnectionEndpoint, ConnectionEndpoint)>,
    targets: FxHashMap<EdgeId, (ConnectionEndpoint, ConnectionEndpoint)>,
}

impl LinkChanges {
    fn collect<N, E, P>(op: &UndoOp<N, E, P>) -> Self {
        let mut links = Self::default();
        links.record(op);
        links
    }

    fn record<N, E, P>(&mut self, op: &UndoOp<N, E, P>) {
        match op {
            UndoOp::Batch { ops, .. } => {
                for op in ops {
                    self.record(op);
                }
            }
            UndoOp::ReparentBranch {
                node,
                old_parent,
                new_parent,
                ..
            } => {
                self.parents
                    .entry(*node)
                    .or_insert((*old_parent, *new_parent))
                    .1 = *new_parent;
            }
            UndoOp::SetContainer {
                node,
                before,
                after,
            } => {
                self.containers.entry(*node).or_insert((*before, *after)).1 = *after;
            }
            UndoOp::Delete {
                reparented_branches,
                reparented_containers,
                ..
            } => {
                for &(id, before, after) in reparented_branches {
                    self.parents.entry(id).or_insert((before, after)).1 = after;
                }
                for &(id, before, after) in reparented_containers {
                    self.containers.entry(id).or_insert((before, after)).1 = after;
                }
            }
            UndoOp::Reconnect {
                edge,
                old_source,
                old_source_anchor,
                old_target,
                old_target_anchor,
                new_source,
                new_source_anchor,
                new_target,
                new_target_anchor,
                ..
            } => {
                let source = ConnectionEndpoint::new(*new_source, *new_source_anchor);
                let target = ConnectionEndpoint::new(*new_target, *new_target_anchor);
                self.sources
                    .entry(*edge)
                    .or_insert((
                        ConnectionEndpoint::new(*old_source, *old_source_anchor),
                        source,
                    ))
                    .1 = source;
                self.targets
                    .entry(*edge)
                    .or_insert((
                        ConnectionEndpoint::new(*old_target, *old_target_anchor),
                        target,
                    ))
                    .1 = target;
            }
            _ => {}
        }
    }
}

fn remotely_changed<T: PartialEq>(change: Option<&(T, T)>, live: &T) -> bool {
    change.is_some_and(|(before, after)| before == after && live != before)
}

struct Staged<'a, N, E, P> {
    gate: StagedPolicyGate,
    links: LinkChanges,
    graph: Graph<N, E, P>,
    live: &'a Graph<N, E, P>,
    ops: Vec<UndoOp<N, E, P>>,
    eq: Option<&'a PayloadEq<N, E, P>>,
}

fn desired<'a, T: ?Sized>(undo: bool, before: &'a T, after: &'a T) -> &'a T {
    if undo { before } else { after }
}

fn replace<T: Clone>(live: &mut T, target: &T, eq: Option<fn(&T, &T) -> bool>) -> Option<(T, T)> {
    if eq.is_some_and(|eq| eq(live, target)) {
        return None;
    }
    let before = std::mem::replace(live, target.clone());
    Some((before, target.clone()))
}

impl<N: Clone, E: Clone, P: Clone> Staged<'_, N, E, P> {
    fn replay(&mut self, op: &UndoOp<N, E, P>, undo: bool) -> Option<()> {
        macro_rules! property {
            ($id:ident, $table:ident, $field:ident, $op:ident, $before:ident, $after:ident) => {
                if let Some(record) = self.graph.$table.get_mut($id)
                    && let Some((before, after)) = replace(
                        &mut record.$field,
                        desired(undo, $before, $after),
                        Some(PartialEq::eq),
                    )
                {
                    self.ops.push(UndoOp::$op {
                        $id: *$id,
                        before,
                        after,
                    });
                }
            };
        }

        match op {
            UndoOp::Snapshot { .. } => return None,
            UndoOp::Batch { ops, .. } => {
                if undo {
                    for op in ops.iter().rev() {
                        self.replay(op, undo)?;
                    }
                } else {
                    for op in ops {
                        self.replay(op, undo)?;
                    }
                }
            }
            UndoOp::MoveNodes(records) => {
                let mut changed = Vec::new();
                for (node, before, after) in records {
                    if let Some(record) = self.graph.nodes.get_mut(node) {
                        let target = *desired(undo, before, after);
                        if !target.is_finite() {
                            return None;
                        }
                        if target != record.pos {
                            changed.push((
                                *node,
                                std::mem::replace(&mut record.pos, target),
                                target,
                            ));
                        }
                    }
                }
                if !changed.is_empty() {
                    self.ops.push(UndoOp::MoveNodes(changed));
                }
            }
            UndoOp::SetNodesZIndex(records) => {
                let changed: Vec<_> = records
                    .iter()
                    .filter_map(|(id, before, after)| {
                        let record = self.graph.nodes.get_mut(id)?;
                        let target = *desired(undo, before, after);
                        (target != record.z_index)
                            .then(|| (*id, std::mem::replace(&mut record.z_index, target), target))
                    })
                    .collect();
                if !changed.is_empty() {
                    self.ops.push(UndoOp::SetNodesZIndex(changed));
                }
            }
            UndoOp::ResizeNode {
                node,
                before,
                after,
            } => {
                if let Some(record) = self.graph.nodes.get_mut(node) {
                    let mut sizing = *desired(undo, before, after);
                    if before.width == after.width {
                        sizing.width = record.sizing.width;
                    }
                    if before.height == after.height {
                        sizing.height = record.sizing.height;
                    }
                    if !sizing.is_valid() {
                        return None;
                    }
                    if sizing != record.sizing {
                        let before = std::mem::replace(&mut record.sizing, sizing);
                        self.ops.push(UndoOp::ResizeNode {
                            node: *node,
                            before,
                            after: sizing,
                        });
                    }
                }
            }
            UndoOp::UpdateNodeData {
                node,
                before,
                after,
            } => {
                if let Some(record) = self.graph.nodes.get_mut(node)
                    && let Some((before, after)) = replace(
                        &mut record.data,
                        desired(undo, before, after),
                        self.eq.map(|eq| eq.node),
                    )
                {
                    self.ops.push(UndoOp::UpdateNodeData {
                        node: *node,
                        before,
                        after,
                    });
                }
            }
            UndoOp::UpdateEdgeData {
                edge,
                before,
                after,
            } => {
                if let Some(record) = self.graph.edges.get_mut(edge)
                    && let Some((before, after)) = replace(
                        &mut record.data,
                        desired(undo, before, after),
                        self.eq.map(|eq| eq.edge),
                    )
                {
                    self.ops.push(UndoOp::UpdateEdgeData {
                        edge: *edge,
                        before,
                        after,
                    });
                }
            }
            UndoOp::SetNodeHidden {
                node,
                before,
                after,
            } => property!(node, nodes, hidden, SetNodeHidden, before, after),
            UndoOp::SetEdgeLabel {
                edge,
                before,
                after,
            } => property!(edge, edges, label, SetEdgeLabel, before, after),
            UndoOp::SetContainer {
                node,
                before,
                after,
            } => {
                if !self.preserve_container(*node) {
                    property!(node, nodes, container, SetContainer, before, after);
                }
            }
            UndoOp::SetBranchOffset {
                node,
                before,
                after,
            } => property!(node, nodes, branch_offset, SetBranchOffset, before, after),
            UndoOp::SetBranchConnector {
                node,
                before,
                after,
            } => property!(
                node,
                nodes,
                branch_connector,
                SetBranchConnector,
                before,
                after
            ),
            UndoOp::SetBranchLayout {
                node,
                before,
                after,
            } => property!(node, nodes, branch_layout, SetBranchLayout, before, after),
            UndoOp::SetBranchSideLocked {
                node,
                before,
                after,
            } => property!(
                node,
                nodes,
                branch_side_locked,
                SetBranchSideLocked,
                before,
                after
            ),
            UndoOp::SetCollapsed {
                node,
                before,
                after,
            } => property!(node, nodes, collapsed, SetCollapsed, before, after),
            UndoOp::SetContainerCollapsed {
                node,
                before,
                after,
            } => property!(
                node,
                nodes,
                container_collapsed,
                SetContainerCollapsed,
                before,
                after
            ),
            UndoOp::SetEdgeExtraLabels {
                edge,
                before,
                after,
            } => property!(edge, edges, extra_labels, SetEdgeExtraLabels, before, after),
            UndoOp::SetEdgeLabelPlacement {
                edge,
                before,
                after,
            } => property!(
                edge,
                edges,
                label_placement,
                SetEdgeLabelPlacement,
                before,
                after
            ),
            UndoOp::ReparentBranch {
                node,
                old_parent,
                old_order,
                old_side,
                new_parent,
                new_order,
                new_side,
            } => {
                if let Some(live) = self.graph.nodes.get(node) {
                    let parent_changed = old_parent != new_parent && !self.preserve_parent(*node);
                    let order_changed = old_order != new_order;
                    let side_changed = old_side != new_side;
                    if order_changed && !parent_changed && live.branch_parent != *old_parent {
                        return None;
                    }
                    self.set_branch(
                        *node,
                        if parent_changed {
                            *desired(undo, old_parent, new_parent)
                        } else {
                            live.branch_parent
                        },
                        if order_changed {
                            *desired(undo, old_order, new_order)
                        } else {
                            live.sibling_order
                        },
                        if side_changed {
                            *desired(undo, old_side, new_side)
                        } else {
                            live.branch_side
                        },
                    );
                }
            }
            UndoOp::ReorderSiblings { parent, records } => {
                for (node, before, after) in records {
                    if let Some(record) = self.graph.nodes.get(node)
                        && record.branch_parent == *parent
                        && record.branch_summary.is_none()
                    {
                        self.set_branch(
                            *node,
                            *parent,
                            *desired(undo, before, after),
                            record.branch_side,
                        );
                    }
                }
            }
            UndoOp::SetBranchSummary {
                node,
                before,
                after,
                ..
            } => {
                if let Some(record) = self.graph.nodes.get_mut(node)
                    && let Some((before, after)) = replace(
                        &mut record.branch_summary,
                        desired(undo, before, after),
                        Some(PartialEq::eq),
                    )
                {
                    self.ops.push(UndoOp::SetBranchSummary {
                        node: *node,
                        before,
                        after,
                        pruned_by_delete: false,
                    });
                }
            }
            UndoOp::SetNodesMuted { nodes, muted } => {
                let target = *muted != undo;
                let changed: Vec<_> = nodes
                    .iter()
                    .copied()
                    .filter(|node| {
                        self.graph.nodes.get_mut(node).is_some_and(|record| {
                            std::mem::replace(&mut record.muted, target) != target
                        })
                    })
                    .collect();
                if !changed.is_empty() {
                    self.ops.push(UndoOp::SetNodesMuted {
                        nodes: changed,
                        muted: target,
                    });
                }
            }
            UndoOp::SetNodesLocked { nodes, locked } => {
                let target = *locked != undo;
                let changed: Vec<_> = nodes
                    .iter()
                    .copied()
                    .filter(|node| {
                        self.graph.nodes.get_mut(node).is_some_and(|record| {
                            std::mem::replace(&mut record.locked, target) != target
                        })
                    })
                    .collect();
                if !changed.is_empty() {
                    self.ops.push(UndoOp::SetNodesLocked {
                        nodes: changed,
                        locked: target,
                    });
                }
            }
            UndoOp::SetNodeConnectHandleSides {
                node,
                before,
                after,
            } => {
                property!(
                    node,
                    nodes,
                    connect_handle_sides,
                    SetNodeConnectHandleSides,
                    before,
                    after
                );
            }
            UndoOp::SetEdgeRoute {
                edge,
                before_route,
                before_waypoints,
                after_route,
                after_waypoints,
            } => {
                if let Some(record) = self.graph.edges.get_mut(edge) {
                    let route = if before_route == after_route {
                        record.route
                    } else {
                        *desired(undo, before_route, after_route)
                    };
                    // A route-only history entry leaves remote waypoints alone.
                    let waypoints = if before_waypoints == after_waypoints {
                        &record.waypoints
                    } else {
                        desired(undo, before_waypoints, after_waypoints)
                    };
                    if record.route != route || record.waypoints != *waypoints {
                        let after_waypoints = waypoints.clone();
                        let before_waypoints =
                            std::mem::replace(&mut record.waypoints, after_waypoints.clone());
                        let before_route = std::mem::replace(&mut record.route, route);
                        self.ops.push(UndoOp::SetEdgeRoute {
                            edge: *edge,
                            before_route,
                            before_waypoints,
                            after_route: route,
                            after_waypoints,
                        });
                    }
                }
            }
            UndoOp::TranslateEdgeExtraLabels { edge, points } => {
                if let Some(record) = self.graph.edges.get_mut(edge) {
                    let mut changed = Vec::new();
                    for (index, text, before, after) in points {
                        let label = record.extra_labels.get_mut(*index)?;
                        let EdgeLabelPlacement::CanvasPoint(live) = &mut label.placement else {
                            return None;
                        };
                        if label.text != *text || *live != *desired(undo, after, before) {
                            return None;
                        }
                        let target = *desired(undo, before, after);
                        if *live != target {
                            changed.push((
                                *index,
                                text.clone(),
                                std::mem::replace(live, target),
                                target,
                            ));
                        }
                    }
                    if !changed.is_empty() {
                        self.ops.push(UndoOp::TranslateEdgeExtraLabels {
                            edge: *edge,
                            points: changed,
                        });
                    }
                }
            }
            UndoOp::TransferPort {
                port,
                source,
                target,
                old_key,
                new_key,
            } => {
                if let Some(record) = self.graph.ports.get_mut(port) {
                    let owner = *desired(undo, source, target);
                    let key = if old_key == new_key {
                        &record.key
                    } else {
                        desired(undo, old_key, new_key)
                    };
                    if record.node != owner || record.key != *key {
                        let new_key = key.clone();
                        let old_key = std::mem::replace(&mut record.key, new_key.clone());
                        let source = std::mem::replace(&mut record.node, owner);
                        self.ops.push(UndoOp::TransferPort {
                            port: *port,
                            source,
                            target: owner,
                            old_key,
                            new_key,
                        });
                    }
                }
            }
            UndoOp::AddSubgraph {
                nodes,
                ports,
                edges,
            } => {
                if undo {
                    self.remove(nodes, ports, edges)?;
                } else {
                    self.insert(nodes, ports, edges)?;
                }
            }
            UndoOp::Delete {
                nodes,
                ports,
                edges,
                reparented_branches,
                reparented_containers,
            } => {
                if undo {
                    self.insert(nodes, ports, edges)?;
                }
                for (id, before, after) in reparented_branches {
                    if let Some(record) = self.graph.nodes.get(id)
                        && !self.preserve_parent(*id)
                        && record.branch_parent == *desired(undo, after, before)
                    {
                        self.set_branch(
                            *id,
                            *desired(undo, before, after),
                            record.sibling_order,
                            record.branch_side,
                        );
                    }
                }
                for (id, before, after) in reparented_containers {
                    if !self.preserve_container(*id)
                        && let Some(record) = self.graph.nodes.get_mut(id)
                        && record.container == *desired(undo, after, before)
                        && before != after
                    {
                        let after = *desired(undo, before, after);
                        let before = std::mem::replace(&mut record.container, after);
                        self.ops.push(UndoOp::SetContainer {
                            node: *id,
                            before,
                            after,
                        });
                    }
                }
                if !undo {
                    self.remove(nodes, ports, edges)?;
                }
            }
            UndoOp::AddPort(port) => {
                let ports = std::slice::from_ref(port);
                if undo {
                    self.remove(&[], ports, &[])?;
                } else {
                    self.insert(&[], ports, &[])?;
                }
            }
            UndoOp::RemovePort { port, edges } => {
                let ports = std::slice::from_ref(port);
                if undo {
                    self.insert(&[], ports, edges)?;
                } else {
                    self.remove(&[], ports, edges)?;
                }
            }
            UndoOp::RemoveEdge(edge) => {
                let edges = std::slice::from_ref(edge);
                if undo {
                    self.insert(&[], &[], edges)?;
                } else {
                    self.remove(&[], &[], edges)?;
                }
            }
            UndoOp::Connect { added, removed } => {
                if undo && !self.graph.edges.contains_key(&added.id) {
                    return removed.is_empty().then_some(());
                }
                if !undo && !self.removed_edges_unchanged(removed) {
                    return None;
                }
                let added = std::slice::from_ref(added);
                self.remove(&[], &[], desired(undo, added, removed))?;
                self.insert(&[], &[], desired(undo, removed, added))?;
            }
            UndoOp::Reconnect {
                edge,
                old_source,
                old_source_anchor,
                old_target,
                old_target_anchor,
                new_source,
                new_source_anchor,
                new_target,
                new_target_anchor,
                removed,
            } => {
                if !self.graph.edges.contains_key(edge) {
                    return removed.is_empty().then_some(());
                }
                if !undo {
                    if !self.removed_edges_unchanged(removed) {
                        return None;
                    }
                    self.remove(&[], &[], removed)?;
                }
                self.reconnect(
                    *edge,
                    (
                        ConnectionEndpoint::new(*old_source, *old_source_anchor),
                        ConnectionEndpoint::new(*new_source, *new_source_anchor),
                    ),
                    (
                        ConnectionEndpoint::new(*old_target, *old_target_anchor),
                        ConnectionEndpoint::new(*new_target, *new_target_anchor),
                    ),
                    undo,
                )?;
                if undo {
                    self.insert(&[], &[], removed)?;
                }
            }
        }
        Some(())
    }

    fn preserve_parent(&self, id: NodeId) -> bool {
        self.live
            .nodes
            .get(&id)
            .is_some_and(|n| remotely_changed(self.links.parents.get(&id), &n.branch_parent))
    }

    fn preserve_container(&self, id: NodeId) -> bool {
        self.live
            .nodes
            .get(&id)
            .is_some_and(|n| remotely_changed(self.links.containers.get(&id), &n.container))
    }

    fn removed_edges_unchanged(&self, removed: &[Edge<E>]) -> bool {
        removed.iter().all(|expected| {
            self.graph.edges.get(&expected.id).is_none_or(|live| {
                (
                    live.source,
                    live.source_anchor,
                    live.target,
                    live.target_anchor,
                ) == (
                    expected.source,
                    expected.source_anchor,
                    expected.target,
                    expected.target_anchor,
                )
            })
        })
    }

    fn set_branch(&mut self, node: NodeId, parent: Option<NodeId>, order: i64, side: BranchSide) {
        if let Some(record) = self.graph.nodes.get_mut(&node)
            && (
                record.branch_parent,
                record.sibling_order,
                record.branch_side,
            ) != (parent, order, side)
        {
            self.ops.push(UndoOp::ReparentBranch {
                node,
                old_parent: std::mem::replace(&mut record.branch_parent, parent),
                old_order: std::mem::replace(&mut record.sibling_order, order),
                old_side: std::mem::replace(&mut record.branch_side, side),
                new_parent: parent,
                new_order: order,
                new_side: side,
            });
        }
    }

    fn reconnect(
        &mut self,
        id: EdgeId,
        source: (ConnectionEndpoint, ConnectionEndpoint),
        target: (ConnectionEndpoint, ConnectionEndpoint),
        undo: bool,
    ) -> Option<()> {
        let record = self.graph.edges.get_mut(&id)?;
        let live_source = ConnectionEndpoint::new(record.source, record.source_anchor);
        let live_target = ConnectionEndpoint::new(record.target, record.target_anchor);
        let original = self.live.edges.get(&id);
        let endpoint = |live, (before, after), change, initial: Option<ConnectionEndpoint>| {
            if before == after || initial.is_some_and(|v| remotely_changed(change, &v)) {
                live
            } else {
                *desired(undo, &before, &after)
            }
        };
        let source = endpoint(
            live_source,
            source,
            self.links.sources.get(&id),
            original.map(|e| ConnectionEndpoint::new(e.source, e.source_anchor)),
        );
        let target = endpoint(
            live_target,
            target,
            self.links.targets.get(&id),
            original.map(|e| ConnectionEndpoint::new(e.target, e.target_anchor)),
        );
        if (source, target) != (live_source, live_target) {
            self.gate.edges.insert(id);
            record.source = source.node;
            record.source_anchor = source.anchor;
            record.target = target.node;
            record.target_anchor = target.anchor;
            self.ops.push(UndoOp::Reconnect {
                edge: id,
                old_source: live_source.node,
                old_source_anchor: live_source.anchor,
                old_target: live_target.node,
                old_target_anchor: live_target.anchor,
                new_source: source.node,
                new_source_anchor: source.anchor,
                new_target: target.node,
                new_target_anchor: target.anchor,
                removed: Vec::new(),
            });
        }
        Some(())
    }

    fn insert(&mut self, nodes: &[Node<N>], ports: &[Port<P>], edges: &[Edge<E>]) -> Option<()> {
        if nodes.is_empty() && ports.is_empty() && edges.is_empty() {
            return Some(());
        }
        if nodes.iter().any(|n| self.graph.nodes.contains_key(&n.id))
            || ports.iter().any(|p| self.graph.ports.contains_key(&p.id))
            || edges.iter().any(|e| self.graph.edges.contains_key(&e.id))
        {
            return None;
        }
        self.graph
            .nodes
            .extend(nodes.iter().map(|node| (node.id, node.clone())));
        self.graph
            .ports
            .extend(ports.iter().map(|port| (port.id, port.clone())));
        self.graph
            .edges
            .extend(edges.iter().map(|edge| (edge.id, edge.clone())));
        self.gate.edges.extend(edges.iter().map(|edge| edge.id));
        self.ops.push(UndoOp::AddSubgraph {
            nodes: nodes.to_vec(),
            ports: ports.to_vec(),
            edges: edges.to_vec(),
        });
        Some(())
    }

    fn remove(&mut self, nodes: &[Node<N>], ports: &[Port<P>], edges: &[Edge<E>]) -> Option<()> {
        if (!nodes.is_empty() || !ports.is_empty()) && !self.removed_edges_unchanged(edges) {
            return None;
        }
        let nodes: BTreeSet<_> = nodes.iter().map(|n| n.id).collect();
        let ports: BTreeSet<_> = ports.iter().map(|p| p.id).collect();
        let edges: BTreeSet<_> = edges.iter().map(|e| e.id).collect();
        // Deletion owns only the dependencies listed in the original operation.
        if !nodes.is_empty()
            && (self.graph.nodes.values().any(|n| {
                !nodes.contains(&n.id)
                    && (n.branch_parent.is_some_and(|id| nodes.contains(&id))
                        || n.container.is_some_and(|id| nodes.contains(&id)))
            }) || self
                .graph
                .ports
                .values()
                .any(|p| nodes.contains(&p.node) && !ports.contains(&p.id)))
        {
            return None;
        }
        if (!nodes.is_empty() || !ports.is_empty())
            && self.graph.edges.values().any(|e| {
                !edges.contains(&e.id)
                    && (nodes.contains(&e.source)
                        || nodes.contains(&e.target)
                        || e.source_anchor
                            .port_id()
                            .is_some_and(|id| ports.contains(&id))
                        || e.target_anchor
                            .port_id()
                            .is_some_and(|id| ports.contains(&id)))
            })
        {
            return None;
        }
        let nodes: Vec<_> = nodes
            .into_iter()
            .filter_map(|id| self.graph.nodes.remove(&id))
            .collect();
        let ports: Vec<_> = ports
            .into_iter()
            .filter_map(|id| self.graph.ports.remove(&id))
            .collect();
        let edges: Vec<_> = edges
            .into_iter()
            .filter_map(|id| self.graph.edges.remove(&id))
            .collect();
        if !(nodes.is_empty() && ports.is_empty() && edges.is_empty()) {
            self.ops.push(UndoOp::Delete {
                nodes,
                ports,
                edges,
                reparented_branches: Vec::new(),
                reparented_containers: Vec::new(),
            });
        }
        Some(())
    }
}
