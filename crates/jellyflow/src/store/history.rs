use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{
    BranchConnectorStyle, BranchLayoutMode, BranchSide, BranchSummary, Edge, EdgeAnchor,
    EdgeLabelPlacement, EdgeRoute, Graph, Node, NodeSizing, Port,
};

use super::delta::TransactionDiff;
use super::source::GraphIndex;
use super::{ChangeReceipt, GraphSource, GraphStore, RevisionDelta};

mod guarded;
mod replay;

/// Result of replaying the next non-conflicting local history entry.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "receipts are returned without allocation"
)]
pub enum UndoOutcome {
    /// Replayed one entry after discarding any conflicts above it.
    Applied {
        receipt: ChangeReceipt,
        skipped_conflicted: usize,
    },
    /// No entry remained after checking for conflicts.
    Empty {
        skipped_conflicted: usize,
    },
    ReadOnly,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RevisionBump {
    Topology,
    Geometry,
    Content,
}

impl RevisionDelta {
    pub(super) fn labels(before: &[crate::EdgeLabel], after: &[crate::EdgeLabel]) -> Self {
        Self {
            topology: false,
            content: before
                .iter()
                .map(|l| &l.text)
                .ne(after.iter().map(|l| &l.text)),
            geometry: before
                .iter()
                .map(|l| l.placement)
                .ne(after.iter().map(|l| l.placement)),
        }
    }

    fn includes(self, bump: RevisionBump) -> bool {
        match bump {
            RevisionBump::Topology => self.topology,
            RevisionBump::Geometry => self.geometry,
            RevisionBump::Content => self.content,
        }
    }
}

impl RevisionBump {
    pub(super) const ALL: [Self; 3] = [Self::Topology, Self::Geometry, Self::Content];
}

#[derive(Clone)]
pub(super) enum UndoOp<N, E, P> {
    MoveNodes(Vec<(NodeId, CanvasPoint, CanvasPoint)>),
    SetNodesZIndex(Vec<(NodeId, i32, i32)>),
    ResizeNode {
        node: NodeId,
        before: NodeSizing,
        after: NodeSizing,
    },
    UpdateNodeData {
        node: NodeId,
        before: N,
        after: N,
    },
    UpdateEdgeData {
        edge: EdgeId,
        before: E,
        after: E,
    },
    SetNodeHidden {
        node: NodeId,
        before: bool,
        after: bool,
    },
    SetEdgeLabel {
        edge: EdgeId,
        before: Option<String>,
        after: Option<String>,
    },
    SetNodeConnectHandleSides {
        node: NodeId,
        before: Option<crate::SideMask>,
        after: Option<crate::SideMask>,
    },
    ReparentBranch {
        node: NodeId,
        old_parent: Option<NodeId>,
        old_order: i64,
        old_side: BranchSide,
        new_parent: Option<NodeId>,
        new_order: i64,
        new_side: BranchSide,
    },
    ReorderSiblings {
        parent: Option<NodeId>,
        records: Vec<(NodeId, i64, i64)>,
    },
    SetContainer {
        node: NodeId,
        before: Option<NodeId>,
        after: Option<NodeId>,
    },
    SetBranchOffset {
        node: NodeId,
        before: CanvasPoint,
        after: CanvasPoint,
    },
    SetBranchSummary {
        node: NodeId,
        before: Option<BranchSummary>,
        after: Option<BranchSummary>,
        pruned_by_delete: bool,
    },
    SetBranchConnector {
        node: NodeId,
        before: Option<BranchConnectorStyle>,
        after: Option<BranchConnectorStyle>,
    },
    SetBranchLayout {
        node: NodeId,
        before: Option<BranchLayoutMode>,
        after: Option<BranchLayoutMode>,
    },
    SetBranchSideLocked {
        node: NodeId,
        before: bool,
        after: bool,
    },
    SetCollapsed {
        node: NodeId,
        before: bool,
        after: bool,
    },
    SetContainerCollapsed {
        node: NodeId,
        before: bool,
        after: bool,
    },
    SetNodesMuted {
        nodes: Vec<NodeId>,
        muted: bool,
    },
    SetNodesLocked {
        nodes: Vec<NodeId>,
        locked: bool,
    },
    AddSubgraph {
        nodes: Vec<Node<N>>,
        ports: Vec<Port<P>>,
        edges: Vec<Edge<E>>,
    },
    TransferPort {
        port: PortId,
        source: NodeId,
        target: NodeId,
        old_key: String,
        new_key: String,
    },
    AddPort(Port<P>),
    RemovePort {
        port: Port<P>,
        edges: Vec<Edge<E>>,
    },
    Connect {
        added: Edge<E>,
        removed: Vec<Edge<E>>,
    },
    Reconnect {
        edge: EdgeId,
        old_source: NodeId,
        old_source_anchor: EdgeAnchor,
        old_target: NodeId,
        old_target_anchor: EdgeAnchor,
        new_source: NodeId,
        new_source_anchor: EdgeAnchor,
        new_target: NodeId,
        new_target_anchor: EdgeAnchor,
        removed: Vec<Edge<E>>,
    },
    RemoveEdge(Edge<E>),
    SetEdgeExtraLabels {
        edge: EdgeId,
        before: Vec<crate::EdgeLabel>,
        after: Vec<crate::EdgeLabel>,
    },
    TranslateEdgeExtraLabels {
        edge: EdgeId,
        points: Vec<(usize, String, CanvasPoint, CanvasPoint)>,
    },
    SetEdgeLabelPlacement {
        edge: EdgeId,
        before: EdgeLabelPlacement,
        after: EdgeLabelPlacement,
    },
    SetEdgeRoute {
        edge: EdgeId,
        before_route: EdgeRoute,
        before_waypoints: Vec<CanvasPoint>,
        after_route: EdgeRoute,
        after_waypoints: Vec<CanvasPoint>,
    },
    Delete {
        nodes: Vec<Node<N>>,
        ports: Vec<Port<P>>,
        edges: Vec<Edge<E>>,
        reparented_branches: Vec<(NodeId, Option<NodeId>, Option<NodeId>)>,
        reparented_containers: Vec<(NodeId, Option<NodeId>, Option<NodeId>)>,
    },
    Batch {
        ops: Vec<UndoOp<N, E, P>>,
        revisions: RevisionDelta,
    },
    Snapshot {
        revisions: RevisionDelta,
        before: Box<Graph<N, E, P>>,
        after: Box<Graph<N, E, P>>,
    },
}

impl<N, E, P> UndoOp<N, E, P> {
    fn affects_revision(&self, bump: RevisionBump) -> bool {
        match self {
            Self::UpdateNodeData { .. }
            | Self::UpdateEdgeData { .. }
            | Self::SetEdgeLabel { .. } => bump == RevisionBump::Content,
            Self::SetEdgeExtraLabels { before, after, .. } => {
                RevisionDelta::labels(before, after).includes(bump)
            }
            Self::TranslateEdgeExtraLabels { .. }
            | Self::SetBranchOffset { .. }
            | Self::MoveNodes(_)
            | Self::SetNodesZIndex(_)
            | Self::ResizeNode { .. }
            | Self::SetBranchConnector { .. }
            | Self::SetEdgeLabelPlacement { .. }
            | Self::SetEdgeRoute { .. } => bump == RevisionBump::Geometry,
            Self::Batch { revisions, .. } | Self::Snapshot { revisions, .. } => {
                revisions.includes(bump)
            }
            _ => bump == RevisionBump::Topology,
        }
    }
}

pub(super) struct UndoEntry<N, E, P> {
    op: UndoOp<N, E, P>,
    coalesce_key: Option<String>,
    remote_rev: u64,
    undo_direction: bool,
}

impl<N, E, P> GraphStore<N, E, P> {
    #[must_use]
    pub fn with_max_history(mut self, max_history: usize) -> Self {
        if self.max_history == max_history {
            return self;
        }
        self.max_history = max_history;
        if max_history == 0 {
            self.clear_history();
        } else {
            self.undo_stack
                .drain(..self.undo_stack.len().saturating_sub(max_history));
            self.bump_history_epoch();
        }
        self
    }

    /// Clears undo and redo history without cloning or re-indexing the graph.
    pub fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.bump_history_epoch();
    }

    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    #[must_use]
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Wrapping counter for recorded edits (including coalescing), successful undo/redo,
    /// history resets, retention changes, and explicit coalescing boundaries.
    #[must_use]
    pub const fn history_epoch(&self) -> u64 {
        self.history_epoch
    }

    fn bump_history_epoch(&mut self) {
        self.history_epoch = self.history_epoch.wrapping_add(1);
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Breaks coalescing on the latest undo entry so the next gesture starts a fresh undo group.
    pub fn seal_undo_group(&mut self) {
        if let Some(last) = self.undo_stack.back_mut()
            && last.coalesce_key.take().is_some()
        {
            self.bump_history_epoch();
        }
    }

    pub(super) fn bump_revision(&mut self, bump: RevisionBump) {
        match bump {
            RevisionBump::Topology => {
                self.revisions.topology = self.revisions.topology.wrapping_add(1);
            }
            RevisionBump::Geometry => {
                self.revisions.geometry = self.revisions.geometry.wrapping_add(1);
            }
            RevisionBump::Content => {
                self.revisions.content = self.revisions.content.wrapping_add(1);
            }
        }
    }

    pub(super) fn bump_revisions_for(&mut self, op: &UndoOp<N, E, P>) {
        for bump in RevisionBump::ALL {
            if op.affects_revision(bump) {
                self.bump_revision(bump);
            }
        }
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Undoes a document edit when user editing is enabled.
    pub fn undo(&mut self) -> bool {
        matches!(self.undo_receipt(), UndoOutcome::Applied { .. })
    }

    /// Redoes a document edit when user editing is enabled.
    pub fn redo(&mut self) -> bool {
        matches!(self.redo_receipt(), UndoOutcome::Applied { .. })
    }

    /// Undoes the next local entry that still applies and reports its document changes.
    pub fn undo_receipt(&mut self) -> UndoOutcome {
        self.replay_history(true)
    }

    /// Reapplies the next local entry that still applies and reports its document changes.
    pub fn redo_receipt(&mut self) -> UndoOutcome {
        self.replay_history(false)
    }

    fn history_entry(&self, undo: bool, skipped: usize) -> Option<&UndoEntry<N, E, P>> {
        if undo {
            self.undo_stack
                .get(self.undo_stack.len().checked_sub(skipped + 1)?)
        } else {
            self.redo_stack
                .get(self.redo_stack.len().checked_sub(skipped + 1)?)
        }
    }

    fn pop_history(&mut self, undo: bool) -> Option<UndoEntry<N, E, P>> {
        if undo {
            self.undo_stack.pop_back()
        } else {
            self.redo_stack.pop()
        }
    }

    fn discard_conflicted(&mut self, undo: bool, skipped: usize) {
        for _ in 0..skipped {
            self.pop_history(undo);
            self.bump_history_epoch();
        }
    }

    fn replay_history(&mut self, undo: bool) -> UndoOutcome {
        if self.policy.is_read_only() {
            return UndoOutcome::ReadOnly;
        }
        let mut skipped_conflicted = 0;
        loop {
            let Some(entry) = self.history_entry(undo, skipped_conflicted) else {
                self.discard_conflicted(undo, skipped_conflicted);
                return UndoOutcome::Empty { skipped_conflicted };
            };
            let base = self.revisions;
            let (delta, content, full_resync, replacement) = if entry.remote_rev == self.remote_rev
            {
                let prepared = replay::prepare(&entry.op, entry.undo_direction);
                let full = matches!(entry.op, UndoOp::Snapshot { .. });
                let reverse = entry.undo_direction;
                let diff = if full {
                    self.apply_prepared(prepared);
                    TransactionDiff::default()
                } else if reverse {
                    let diff = TransactionDiff::from_undo_ops(
                        &self.graph,
                        std::slice::from_ref(&entry.op),
                        self.payload_eq.as_ref(),
                    );
                    self.apply_prepared(prepared);
                    diff
                } else {
                    // Host equality can panic. Only structural comparisons may follow the write.
                    let payloads =
                        prepared.redo_payload_delta(&self.graph, self.payload_eq.as_ref());
                    self.apply_prepared(prepared);
                    let entry = self
                        .history_entry(undo, skipped_conflicted)
                        .expect("replay preserves history");
                    TransactionDiff::from_redo(&self.graph, &entry.op, payloads)
                };
                let TransactionDiff {
                    mut delta, content, ..
                } = diff;
                if reverse {
                    std::mem::swap(&mut delta.added_nodes, &mut delta.removed_nodes);
                    std::mem::swap(&mut delta.added_edges, &mut delta.removed_edges);
                }
                (delta, content, full, None)
            } else {
                let staged = if matches!(entry.op, UndoOp::Snapshot { .. }) {
                    None
                } else {
                    self.prepare_guarded(&entry.op, entry.undo_direction)
                };
                let Some(guarded::GuardedReplay {
                    index,
                    op,
                    delta,
                    content,
                }) = staged
                else {
                    skipped_conflicted += 1;
                    continue;
                };
                let prepared = replay::prepare(&op, false);
                self.apply_prepared(prepared);
                self.index = index;
                (delta, content, false, Some(op))
            };
            // The entire call, including pending discards, stays atomic if preparation panics.
            self.discard_conflicted(undo, skipped_conflicted);
            let mut entry = self.pop_history(undo).expect("replay preserves history");
            if let Some(op) = replacement {
                // The replacement records the replay just applied, oriented from live to new.
                entry.op = op;
                entry.undo_direction = true;
            } else {
                entry.undo_direction = !entry.undo_direction;
            }
            self.bump_revisions_for(&entry.op);
            entry.remote_rev = self.remote_rev;
            entry.coalesce_key = None;
            if undo {
                self.redo_stack.push(entry);
            } else if self.max_history != 0 {
                if self.undo_stack.len() >= self.max_history {
                    self.undo_stack.pop_front();
                }
                self.undo_stack.push_back(entry);
            }
            self.bump_history_epoch();
            let receipt =
                ChangeReceipt::from_transition(self.document_key(), base, self.revisions, delta)
                    .with_content_delta(content)
                    .with_full_resync(full_resync);
            return UndoOutcome::Applied {
                receipt,
                skipped_conflicted,
            };
        }
    }

    fn insert_node_raw(&mut self, node: Node<N>) {
        self.index.insert_node_hierarchy(&node);
        self.graph.nodes.insert(node.id, node);
    }

    fn remove_node_raw(&mut self, node_id: NodeId) {
        if let Some(node) = self.graph.nodes.remove(&node_id) {
            self.index.remove_node_hierarchy(&node);
            self.index.node_ports.remove(&node_id);
            self.index.node_edges.remove(&node_id);
        }
    }

    fn insert_edge_raw(&mut self, edge: Edge<E>) {
        self.index.insert_edge(
            edge.id,
            edge.source,
            edge.target,
            edge.source_anchor,
            edge.target_anchor,
        );
        self.graph.edges.insert(edge.id, edge);
    }

    fn remove_edge_raw(&mut self, edge_id: EdgeId) {
        if let Some(edge) = self.graph.edges.remove(&edge_id) {
            self.index.remove_edge(
                edge_id,
                edge.source,
                edge.target,
                edge.source_anchor,
                edge.target_anchor,
            );
        }
    }

    fn reconnect_raw(
        &mut self,
        id: EdgeId,
        source: NodeId,
        source_anchor: EdgeAnchor,
        target: NodeId,
        target_anchor: EdgeAnchor,
    ) {
        if let Some(edge) = self.graph.edges.get_mut(&id) {
            self.index.remove_edge(
                id,
                edge.source,
                edge.target,
                edge.source_anchor,
                edge.target_anchor,
            );
            edge.source = source;
            edge.source_anchor = source_anchor;
            edge.target = target;
            edge.target_anchor = target_anchor;
            self.index
                .insert_edge(id, source, target, source_anchor, target_anchor);
        }
    }

    fn translate_edge_extra_labels_raw(
        &mut self,
        edge: EdgeId,
        points: impl IntoIterator<Item = (usize, CanvasPoint)>,
    ) {
        if let Some(edge) = self.graph.edges.get_mut(&edge) {
            for (index, point) in points {
                if let Some(label) = edge.extra_labels.get_mut(index)
                    && matches!(label.placement, EdgeLabelPlacement::CanvasPoint(_))
                {
                    label.placement = EdgeLabelPlacement::CanvasPoint(point);
                }
            }
        }
    }

    fn transfer_port_raw(&mut self, id: PortId, owner: NodeId, key: &str) {
        if let Some(port) = self.graph.ports.get_mut(&id) {
            // Moving the owner must leave the port's incident edges intact.
            self.index.detach_port(port.node, id);
            port.node = owner;
            key.clone_into(&mut port.key);
            self.index.insert_port(owner, id);
        }
    }

    fn insert_port_raw(&mut self, port: Port<P>) {
        self.index.insert_port(port.node, port.id);
        self.graph.ports.insert(port.id, port);
    }

    fn remove_port_raw(&mut self, port_id: PortId) {
        if let Some(port) = self.graph.ports.remove(&port_id) {
            self.index.remove_port(port.node, port_id);
        }
    }

    fn set_node_branch_raw(
        &mut self,
        node_id: NodeId,
        new_parent: Option<NodeId>,
        new_order: i64,
        new_side: BranchSide,
    ) {
        if let Some(node) = self.graph.nodes.get_mut(&node_id) {
            self.index.remove_node_hierarchy(node);
            node.branch_parent = new_parent;
            node.sibling_order = new_order;
            node.branch_side = new_side;
            self.index.insert_node_hierarchy(node);
        }
    }

    fn set_node_container_raw(&mut self, node_id: NodeId, new_container: Option<NodeId>) {
        if let Some(node) = self.graph.nodes.get_mut(&node_id) {
            self.index.remove_node_hierarchy(node);
            node.container = new_container;
            self.index.insert_node_hierarchy(node);
        }
    }

    pub(super) fn apply_redo_op(&mut self, op: &UndoOp<N, E, P>) {
        self.apply_prepared(replay::prepare(op, false));
    }

    fn replay_redo(&mut self, op: UndoOp<N, E, P>) {
        match op {
            UndoOp::MoveNodes(records) => {
                for (id, _, after) in records {
                    if let Some(node) = self.graph.nodes.get_mut(&id) {
                        node.pos = after;
                    }
                }
            }
            UndoOp::SetNodesZIndex(records) => {
                for (id, _, after) in records {
                    if let Some(node) = self.graph.nodes.get_mut(&id) {
                        node.z_index = after;
                    }
                }
            }
            UndoOp::ResizeNode { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.sizing = after;
                }
            }
            UndoOp::UpdateNodeData { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.data = after;
                }
            }
            UndoOp::UpdateEdgeData { edge, after, .. } => {
                if let Some(e) = self.graph.edges.get_mut(&edge) {
                    e.data = after;
                }
            }
            UndoOp::SetNodeHidden { node, after, .. } => {
                if let Some(node) = self.graph.nodes.get_mut(&node) {
                    node.hidden = after;
                }
            }
            UndoOp::SetEdgeLabel { edge, after, .. } => {
                if let Some(edge) = self.graph.edges.get_mut(&edge) {
                    edge.label = after;
                }
            }
            UndoOp::SetNodeConnectHandleSides { node, after, .. } => {
                if let Some(node) = self.graph.nodes.get_mut(&node) {
                    node.connect_handle_sides = after;
                }
            }
            UndoOp::ReparentBranch {
                node,
                new_parent,
                new_order,
                new_side,
                ..
            } => {
                self.set_node_branch_raw(node, new_parent, new_order, new_side);
            }
            UndoOp::ReorderSiblings { parent, records } => {
                for (node_id, _, after_order) in records {
                    let side = self
                        .graph
                        .nodes
                        .get(&node_id)
                        .map_or(BranchSide::Auto, |n| n.branch_side);
                    self.set_node_branch_raw(node_id, parent, after_order, side);
                }
            }
            UndoOp::SetContainer { node, after, .. } => {
                self.set_node_container_raw(node, after);
            }
            UndoOp::SetBranchOffset { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.branch_offset = after;
                }
            }
            UndoOp::SetBranchSummary { node, after, .. } => {
                if let Some(record) = self.graph.nodes.get_mut(&node) {
                    self.index.remove_node_hierarchy(record);
                    record.branch_summary = after;
                    self.index.insert_node_hierarchy(record);
                }
            }
            UndoOp::SetBranchConnector { node, after, .. } => {
                if let Some(record) = self.graph.nodes.get_mut(&node) {
                    record.branch_connector = after;
                }
            }
            UndoOp::SetBranchLayout { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.branch_layout = after;
                }
            }
            UndoOp::SetBranchSideLocked { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.branch_side_locked = after;
                }
            }
            UndoOp::SetCollapsed { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.collapsed = after;
                }
            }
            UndoOp::SetContainerCollapsed { node, after, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.container_collapsed = after;
                }
            }
            UndoOp::SetNodesMuted { nodes, muted } => {
                for id in nodes {
                    if let Some(node) = self.graph.nodes.get_mut(&id) {
                        node.muted = muted;
                    }
                }
            }
            UndoOp::SetNodesLocked { nodes, locked } => {
                for id in nodes {
                    if let Some(node) = self.graph.nodes.get_mut(&id) {
                        node.locked = locked;
                    }
                }
            }
            UndoOp::AddSubgraph {
                nodes,
                ports,
                edges,
            } => {
                for n in nodes {
                    self.insert_node_raw(n);
                }
                for p in ports {
                    self.insert_port_raw(p);
                }
                for e in edges {
                    self.insert_edge_raw(e);
                }
            }
            UndoOp::TransferPort {
                port,
                target,
                new_key,
                ..
            } => self.transfer_port_raw(port, target, &new_key),
            UndoOp::AddPort(port) => self.insert_port_raw(port),
            UndoOp::RemovePort { port, edges } => {
                for e in edges {
                    self.remove_edge_raw(e.id);
                }
                self.remove_port_raw(port.id);
            }
            UndoOp::Connect { added, removed } => {
                for e in removed {
                    self.remove_edge_raw(e.id);
                }
                self.insert_edge_raw(added);
            }
            UndoOp::Reconnect {
                edge,
                new_source,
                new_source_anchor,
                new_target,
                new_target_anchor,
                removed,
                ..
            } => {
                for e in removed {
                    self.remove_edge_raw(e.id);
                }
                self.reconnect_raw(
                    edge,
                    new_source,
                    new_source_anchor,
                    new_target,
                    new_target_anchor,
                );
            }
            UndoOp::RemoveEdge(edge) => self.remove_edge_raw(edge.id),
            UndoOp::SetEdgeExtraLabels { edge, after, .. } => {
                if let Some(e) = self.graph.edges.get_mut(&edge) {
                    e.extra_labels = after;
                }
            }
            UndoOp::TranslateEdgeExtraLabels { edge, points } => {
                self.translate_edge_extra_labels_raw(
                    edge,
                    points.into_iter().map(|(i, _, _, p)| (i, p)),
                );
            }
            UndoOp::SetEdgeLabelPlacement { edge, after, .. } => {
                if let Some(e) = self.graph.edges.get_mut(&edge) {
                    e.label_placement = after;
                }
            }
            UndoOp::SetEdgeRoute {
                edge,
                after_route,
                after_waypoints,
                ..
            } => {
                if let Some(e) = self.graph.edges.get_mut(&edge) {
                    e.route = after_route;
                    e.waypoints = after_waypoints;
                }
            }
            UndoOp::Delete {
                nodes,
                ports,
                edges,
                reparented_branches,
                reparented_containers,
            } => {
                for e in edges {
                    self.remove_edge_raw(e.id);
                }
                for p in ports {
                    self.remove_port_raw(p.id);
                }
                for (nid, _, after_parent) in reparented_branches {
                    if let Some((ord, side)) = self
                        .graph
                        .nodes
                        .get(&nid)
                        .map(|n| (n.sibling_order, n.branch_side))
                    {
                        self.set_node_branch_raw(nid, after_parent, ord, side);
                    }
                }
                for (nid, _, after_container) in reparented_containers {
                    self.set_node_container_raw(nid, after_container);
                }
                for n in nodes {
                    self.remove_node_raw(n.id);
                }
            }
            UndoOp::Batch { ops, .. } => {
                for sub in ops {
                    self.replay_redo(sub);
                }
            }
            UndoOp::Snapshot { after, .. } => {
                self.graph = *after;
                self.index = GraphIndex::rebuild(&self.graph);
            }
        }
    }

    pub(super) fn replay_undo(&mut self, op: UndoOp<N, E, P>) {
        match op {
            UndoOp::MoveNodes(records) => {
                for (id, before, _) in records {
                    if let Some(node) = self.graph.nodes.get_mut(&id) {
                        node.pos = before;
                    }
                }
            }
            UndoOp::SetNodesZIndex(records) => {
                for (id, before, _) in records {
                    if let Some(node) = self.graph.nodes.get_mut(&id) {
                        node.z_index = before;
                    }
                }
            }
            UndoOp::ResizeNode { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.sizing = before;
                }
            }
            UndoOp::UpdateNodeData { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.data = before;
                }
            }
            UndoOp::UpdateEdgeData { edge, before, .. } => {
                if let Some(e) = self.graph.edges.get_mut(&edge) {
                    e.data = before;
                }
            }
            UndoOp::SetNodeHidden { node, before, .. } => {
                if let Some(node) = self.graph.nodes.get_mut(&node) {
                    node.hidden = before;
                }
            }
            UndoOp::SetEdgeLabel { edge, before, .. } => {
                if let Some(edge) = self.graph.edges.get_mut(&edge) {
                    edge.label = before;
                }
            }
            UndoOp::SetNodeConnectHandleSides { node, before, .. } => {
                if let Some(node) = self.graph.nodes.get_mut(&node) {
                    node.connect_handle_sides = before;
                }
            }
            UndoOp::ReparentBranch {
                node,
                old_parent,
                old_order,
                old_side,
                ..
            } => {
                self.set_node_branch_raw(node, old_parent, old_order, old_side);
            }
            UndoOp::ReorderSiblings { parent, records } => {
                for (node_id, before_order, _) in records {
                    let side = self
                        .graph
                        .nodes
                        .get(&node_id)
                        .map_or(BranchSide::Auto, |n| n.branch_side);
                    self.set_node_branch_raw(node_id, parent, before_order, side);
                }
            }
            UndoOp::SetContainer { node, before, .. } => {
                self.set_node_container_raw(node, before);
            }
            UndoOp::SetBranchOffset { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.branch_offset = before;
                }
            }
            UndoOp::SetBranchSummary { node, before, .. } => {
                if let Some(record) = self.graph.nodes.get_mut(&node) {
                    self.index.remove_node_hierarchy(record);
                    record.branch_summary = before;
                    self.index.insert_node_hierarchy(record);
                }
            }
            UndoOp::SetBranchConnector { node, before, .. } => {
                if let Some(record) = self.graph.nodes.get_mut(&node) {
                    record.branch_connector = before;
                }
            }
            UndoOp::SetBranchLayout { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.branch_layout = before;
                }
            }
            UndoOp::SetBranchSideLocked { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.branch_side_locked = before;
                }
            }
            UndoOp::SetCollapsed { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.collapsed = before;
                }
            }
            UndoOp::SetContainerCollapsed { node, before, .. } => {
                if let Some(n) = self.graph.nodes.get_mut(&node) {
                    n.container_collapsed = before;
                }
            }
            UndoOp::SetNodesMuted { nodes, muted } => {
                for id in nodes {
                    if let Some(node) = self.graph.nodes.get_mut(&id) {
                        node.muted = !muted;
                    }
                }
            }
            UndoOp::SetNodesLocked { nodes, locked } => {
                for id in nodes {
                    if let Some(node) = self.graph.nodes.get_mut(&id) {
                        node.locked = !locked;
                    }
                }
            }
            UndoOp::AddSubgraph {
                nodes,
                ports,
                edges,
            } => {
                for e in edges {
                    self.remove_edge_raw(e.id);
                }
                for p in ports {
                    self.remove_port_raw(p.id);
                }
                for n in nodes {
                    self.remove_node_raw(n.id);
                }
            }
            UndoOp::TransferPort {
                port,
                source,
                old_key,
                ..
            } => self.transfer_port_raw(port, source, &old_key),
            UndoOp::AddPort(port) => self.remove_port_raw(port.id),
            UndoOp::RemovePort { port, edges } => {
                self.insert_port_raw(port);
                for e in edges {
                    self.insert_edge_raw(e);
                }
            }
            UndoOp::Connect { added, removed } => {
                self.remove_edge_raw(added.id);
                for e in removed {
                    self.insert_edge_raw(e);
                }
            }
            UndoOp::Reconnect {
                edge,
                old_source,
                old_source_anchor,
                old_target,
                old_target_anchor,
                removed,
                ..
            } => {
                self.reconnect_raw(
                    edge,
                    old_source,
                    old_source_anchor,
                    old_target,
                    old_target_anchor,
                );
                for e in removed {
                    self.insert_edge_raw(e);
                }
            }
            UndoOp::RemoveEdge(edge) => self.insert_edge_raw(edge),
            UndoOp::SetEdgeExtraLabels { edge, before, .. } => {
                if let Some(e) = self.graph.edges.get_mut(&edge) {
                    e.extra_labels = before;
                }
            }
            UndoOp::TranslateEdgeExtraLabels { edge, points } => {
                self.translate_edge_extra_labels_raw(
                    edge,
                    points.into_iter().map(|(i, _, p, _)| (i, p)),
                );
            }
            UndoOp::SetEdgeLabelPlacement { edge, before, .. } => {
                if let Some(e) = self.graph.edges.get_mut(&edge) {
                    e.label_placement = before;
                }
            }
            UndoOp::SetEdgeRoute {
                edge,
                before_route,
                before_waypoints,
                ..
            } => {
                if let Some(e) = self.graph.edges.get_mut(&edge) {
                    e.route = before_route;
                    e.waypoints = before_waypoints;
                }
            }
            UndoOp::Delete {
                nodes,
                ports,
                edges,
                reparented_branches,
                reparented_containers,
            } => {
                for n in nodes {
                    self.insert_node_raw(n);
                }
                for (nid, before_parent, _) in reparented_branches {
                    if let Some((ord, side)) = self
                        .graph
                        .nodes
                        .get(&nid)
                        .map(|n| (n.sibling_order, n.branch_side))
                    {
                        self.set_node_branch_raw(nid, before_parent, ord, side);
                    }
                }
                for (nid, before_container, _) in reparented_containers {
                    self.set_node_container_raw(nid, before_container);
                }
                for p in ports {
                    self.insert_port_raw(p);
                }
                for e in edges {
                    self.insert_edge_raw(e);
                }
            }
            UndoOp::Batch { ops, .. } => {
                for sub in ops.into_iter().rev() {
                    self.replay_undo(sub);
                }
            }
            UndoOp::Snapshot { before, .. } => {
                self.graph = *before;
                self.index = GraphIndex::rebuild(&self.graph);
            }
        }
    }

    pub(super) fn push_undo_op(&mut self, mut op: UndoOp<N, E, P>, coalesce_key: Option<String>) {
        self.redo_stack.clear();
        if self.max_history == 0 {
            return;
        }
        self.bump_history_epoch();

        if let Some(key) = &coalesce_key
            && let Some(last) = self.undo_stack.back_mut()
            && last.remote_rev == self.remote_rev
            && last.coalesce_key.as_deref() == Some(key.as_str())
        {
            match (&mut last.op, &mut op) {
                (
                    UndoOp::UpdateNodeData {
                        node: prev_node,
                        after: prev_after,
                        ..
                    },
                    UndoOp::UpdateNodeData {
                        node: next_node,
                        after: next_after,
                        ..
                    },
                ) if *prev_node == *next_node => {
                    std::mem::swap(prev_after, next_after);
                    return;
                }
                (
                    UndoOp::UpdateEdgeData {
                        edge: prev_edge,
                        after: prev_after,
                        ..
                    },
                    UndoOp::UpdateEdgeData {
                        edge: next_edge,
                        after: next_after,
                        ..
                    },
                ) if *prev_edge == *next_edge => {
                    std::mem::swap(prev_after, next_after);
                    return;
                }
                _ => {}
            }
        }

        while self.undo_stack.len() >= self.max_history {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(UndoEntry {
            op,
            coalesce_key,
            remote_rev: self.remote_rev,
            undo_direction: true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrating_a_summary_retains_one_range_in_history() {
        let mut graph: crate::Graph = crate::Graph::new();
        let card = || Node::new("card", CanvasPoint::default(), ());
        let a = graph.add_node(card());
        let b = graph.add_node(card());
        let children: Vec<_> = (0..128)
            .map(|i| graph.add_node(card().with_branch_parent(a, i)))
            .collect();
        let owner = graph
            .add_node(card().with_branch_summary(BranchSummary::new(a, children.iter().copied())));
        let mut store = GraphStore::new(graph.clone());
        store
            .transaction(|tx| {
                for (i, &id) in children.iter().enumerate() {
                    tx.reparent_branch(id, Some(b), i as i64, None)?;
                }
                Ok(())
            })
            .unwrap();
        let UndoOp::Batch { ops, .. } = &store.undo_stack.back().unwrap().op else {
            panic!()
        };
        let retained = ops
            .iter()
            .filter_map(|op| match op {
                UndoOp::SetBranchSummary { before, after, .. } => Some(
                    before
                        .iter()
                        .chain(after)
                        .map(|r| r.targets.len())
                        .sum::<usize>(),
                ),
                _ => None,
            })
            .sum::<usize>();
        assert_eq!(retained, children.len());
        assert!(store.graph().nodes[&owner].branch_summary.is_none());
        assert!(store.undo());
        assert_eq!(store.graph(), &graph);
        assert!(store.redo());
        store.graph().validate().unwrap();
    }
}
