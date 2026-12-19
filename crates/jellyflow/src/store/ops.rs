use std::collections::BTreeSet;

use rustc_hash::FxHashSet;

use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{
    BranchConnectorStyle, BranchLayoutMode, BranchSide, BranchSummary, Edge, EdgeEndpoint,
    EdgeKind, EdgeRoute, GraphValidationError, Node, NodeSizing, Port, valid_origin,
};
use crate::policy::{ConnectionDecision, ConnectionEndpoint};

use super::history::{NodeLockState, RevisionBump, UndoOp};
use super::{ChangeSummary, GraphSource, GraphStore, StoreError};

type ExecResult<T, N, E, P> = Result<(T, UndoOp<N, E, P>), StoreError>;
type OptExecResult<T, N, E, P> = Result<(T, Option<UndoOp<N, E, P>>), StoreError>;

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    pub fn add_node(&mut self, node: Node<N>) -> Result<NodeId, StoreError> {
        self.add_node_with_ports(node, std::iter::empty())
    }

    pub fn add_node_with_ports(
        &mut self,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
    ) -> Result<NodeId, StoreError> {
        let (id, op) = self.exec_add_node_with_ports(node, ports)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(id)
    }

    pub fn add_port(&mut self, port: Port<P>) -> Result<PortId, StoreError> {
        let (id, op) = self.exec_add_port(port)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(id)
    }

    pub fn remove_port(&mut self, port: PortId) -> Result<Port<P>, StoreError> {
        let (removed, op) = self.exec_remove_port(port)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(removed)
    }

    /// Mutates a node's typed payload directly in place as one undo step.
    /// Increments only `revisions.content` (avoiding full spatial/routing view resync).
    pub fn update_node_data<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        let (out, op) = self.exec_update_node_data(node, f)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Content);
        Ok(out)
    }

    /// Mutates a node's typed payload while coalescing consecutive edits with the same `coalesce_key`.
    pub fn update_node_data_coalesced<R>(
        &mut self,
        node: NodeId,
        coalesce_key: impl Into<String>,
        f: impl FnOnce(&mut N) -> R,
    ) -> Result<R, StoreError> {
        let key = coalesce_key.into();
        let (out, op) = self.exec_update_node_data(node, f)?;
        self.push_undo_op(op, Some(key));
        self.bump_revision(RevisionBump::Content);
        Ok(out)
    }

    pub fn move_nodes(
        &mut self,
        moves: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_move_nodes(moves)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Geometry);
        Ok(true)
    }

    pub fn resize_node(&mut self, id: NodeId, sizing: NodeSizing) -> Result<bool, StoreError> {
        let Some(op) = self.exec_resize_node(id, sizing)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Geometry);
        Ok(true)
    }

    pub fn set_branch_summary(
        &mut self,
        node: NodeId,
        summary: Option<BranchSummary>,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_branch_summary(node, summary))
    }

    pub fn set_branch_connector(
        &mut self,
        node: NodeId,
        connector: Option<BranchConnectorStyle>,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_branch_connector(node, connector))
    }

    pub fn reparent_branch(
        &mut self,
        node: NodeId,
        parent: Option<NodeId>,
        sibling_order: i64,
        side: Option<BranchSide>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_reparent_branch(node, parent, sibling_order, side)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(true)
    }

    pub fn reorder_siblings(
        &mut self,
        parent: Option<NodeId>,
        ordered_nodes: Vec<NodeId>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_reorder_siblings(parent, ordered_nodes)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(true)
    }

    pub fn set_container(
        &mut self,
        node: NodeId,
        container: Option<NodeId>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_set_container(node, container)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(true)
    }

    pub fn set_branch_offset(
        &mut self,
        node: NodeId,
        offset: CanvasPoint,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_branch_offset(node, offset))
    }

    pub fn set_branch_layout(
        &mut self,
        node: NodeId,
        layout: Option<BranchLayoutMode>,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_branch_layout(node, layout))
    }

    pub fn set_branch_side_locked(
        &mut self,
        node: NodeId,
        locked: bool,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_branch_side_locked(node, locked))
    }

    pub fn set_collapsed(&mut self, node: NodeId, collapsed: bool) -> Result<bool, StoreError> {
        let Some(op) = self.exec_set_collapsed(node, collapsed)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(true)
    }

    /// Sets the application bypass flag on all specified nodes in one undo step.
    pub fn set_nodes_muted(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        muted: bool,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_nodes_muted(nodes, muted))
    }

    /// Overrides both drag and resize permissions in one undo step.
    pub fn set_nodes_locked(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        locked: bool,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_nodes_locked(nodes, locked))
    }

    pub fn connect_with_data(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        data: E,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        let ((id, replaced), op) = self.exec_connect_with_data(a, b, kind, data)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok((id, replaced))
    }

    pub fn reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        target: ConnectionEndpoint,
    ) -> Result<Vec<EdgeId>, StoreError> {
        let (replaced, op) = self.exec_reconnect(edge_id, endpoint, target)?;
        if let Some(op) = op {
            self.push_undo_op(op, None);
            self.bump_revision(RevisionBump::Topology);
        }
        Ok(replaced)
    }

    pub fn disconnect(&mut self, edge_id: EdgeId) -> Result<Edge<E>, StoreError> {
        let (removed, op) = self.exec_disconnect(edge_id)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        Ok(removed)
    }

    pub fn set_edge_route(
        &mut self,
        edge_id: EdgeId,
        route: EdgeRoute,
        waypoints: Option<Vec<CanvasPoint>>,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_set_edge_route(edge_id, route, waypoints)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Geometry);
        Ok(true)
    }

    pub fn delete(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> ChangeSummary {
        let (summary, op) = self.exec_delete(nodes, edges);
        if let Some(op) = op {
            self.push_undo_op(op, None);
            self.bump_revision(RevisionBump::Topology);
        }
        summary
    }

    pub(super) fn exec_add_node_with_ports(
        &mut self,
        node: Node<N>,
        ports: impl IntoIterator<Item = Port<P>>,
    ) -> ExecResult<NodeId, N, E, P> {
        if node.branch_connector.is_some_and(|style| !style.is_valid())
            || !node.pos.is_finite()
            || !node.branch_offset.is_finite()
            || !valid_origin(node.origin)
            || !node.sizing.is_valid()
            || !node.extent.is_valid()
        {
            return Err(StoreError::InvalidGeometry);
        }
        let id = node.id;
        if self.graph.nodes.contains_key(&id) {
            return Err(StoreError::DuplicateNode(id));
        }
        if let Some(summary) = &node.branch_summary {
            self.validate_summary(id, node.branch_parent, summary)?;
        }
        if let Some(parent) = node.branch_parent {
            if self.branch_has_ancestor(parent, id) {
                return Err(StoreError::BranchCycle { node: id, parent });
            }
            if !self.graph.nodes.contains_key(&parent) {
                return Err(StoreError::MissingNode(parent));
            }
        }
        if let Some(container) = node.container {
            if container == id {
                return Err(StoreError::ContainerCycle {
                    node: id,
                    container,
                });
            }
            if !self.graph.nodes.contains_key(&container) {
                return Err(StoreError::MissingNode(container));
            }
        }
        let mut seen_keys = BTreeSet::new();
        let mut seen_port_ids = BTreeSet::new();
        let mut prepared_ports = Vec::new();
        for mut port in ports {
            port.node = id;
            if self.graph.ports.contains_key(&port.id) || !seen_port_ids.insert(port.id) {
                return Err(StoreError::DuplicatePort(port.id));
            }
            if port.key.trim().is_empty() {
                return Err(StoreError::Validation(
                    1,
                    vec![GraphValidationError::EmptyPortKey(port.id)],
                ));
            }
            if !seen_keys.insert(port.key.clone()) {
                return Err(StoreError::Validation(
                    1,
                    vec![GraphValidationError::DuplicatePortKey {
                        node: id,
                        key: port.key,
                    }],
                ));
            }
            prepared_ports.push(port);
        }

        let parent = node.branch_parent;
        let op = UndoOp::AddSubgraph {
            nodes: vec![node],
            ports: prepared_ports,
            edges: Vec::new(),
        };
        let op = self.apply_branch_edit(op, parent, None)?;
        Ok((id, op))
    }

    pub(super) fn exec_add_port(&mut self, port: Port<P>) -> ExecResult<PortId, N, E, P> {
        if !self.graph.nodes.contains_key(&port.node) {
            return Err(StoreError::MissingNode(port.node));
        }
        if self.graph.ports.contains_key(&port.id) {
            return Err(StoreError::DuplicatePort(port.id));
        }
        if port.key.trim().is_empty() {
            return Err(StoreError::Validation(
                1,
                vec![GraphValidationError::EmptyPortKey(port.id)],
            ));
        }
        let duplicate_key = self.index.node_ports.get(&port.node).is_some_and(|pids| {
            pids.iter()
                .filter_map(|pid| self.graph.ports.get(pid))
                .any(|p| p.key == port.key)
        });
        if duplicate_key {
            return Err(StoreError::Validation(
                1,
                vec![GraphValidationError::DuplicatePortKey {
                    node: port.node,
                    key: port.key,
                }],
            ));
        }
        let id = port.id;
        let op = UndoOp::AddPort(port);
        self.apply_redo_op(&op);
        Ok((id, op))
    }

    pub(super) fn exec_remove_port(&mut self, port_id: PortId) -> ExecResult<Port<P>, N, E, P> {
        let Some(port) = self.graph.ports.get(&port_id).cloned() else {
            return Err(StoreError::MissingPort(port_id));
        };
        let incident_ids: Vec<EdgeId> = self
            .index
            .port_edges
            .get(&port_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        let edges: Vec<Edge<E>> = incident_ids
            .into_iter()
            .filter_map(|eid| self.graph.edges.get(&eid).cloned())
            .collect();
        let op = UndoOp::RemovePort {
            port: port.clone(),
            edges,
        };
        self.apply_redo_op(&op);
        Ok((port, op))
    }

    pub(super) fn exec_update_node_data<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut N) -> R,
    ) -> ExecResult<R, N, E, P> {
        let entry = self
            .graph
            .nodes
            .get_mut(&node)
            .ok_or(StoreError::MissingNode(node))?;
        let before = entry.data.clone();
        let out = f(&mut entry.data);
        let after = entry.data.clone();
        Ok((
            out,
            UndoOp::UpdateNodeData {
                node,
                before,
                after,
            },
        ))
    }

    pub(super) fn exec_move_nodes(
        &mut self,
        moves: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let moves: Vec<_> = moves.into_iter().collect();
        if moves.is_empty() {
            return Ok(None);
        }
        let mut records = Vec::with_capacity(moves.len());
        let mut any_changed = false;
        for &(id, pos) in &moves {
            if !pos.is_finite() {
                return Err(StoreError::InvalidGeometry);
            }
            let node = self
                .graph
                .nodes
                .get(&id)
                .ok_or(StoreError::MissingNode(id))?;
            if node.pos != pos {
                any_changed = true;
            }
            records.push((id, node.pos, pos));
        }
        if !any_changed {
            return Ok(None);
        }
        for &(id, _, after) in &records {
            if let Some(node) = self.graph.nodes.get_mut(&id) {
                node.pos = after;
            }
        }
        Ok(Some(UndoOp::MoveNodes(records)))
    }

    pub(super) fn exec_resize_node(
        &mut self,
        id: NodeId,
        sizing: NodeSizing,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if !sizing.is_valid() {
            return Err(StoreError::InvalidGeometry);
        }
        let current = self
            .graph
            .nodes
            .get(&id)
            .ok_or(StoreError::MissingNode(id))?
            .sizing;
        if current == sizing {
            return Ok(None);
        }
        if let Some(node) = self.graph.nodes.get_mut(&id) {
            node.sizing = sizing;
        }
        Ok(Some(UndoOp::ResizeNode {
            node: id,
            before: current,
            after: sizing,
        }))
    }

    pub(super) fn validate_summary(
        &self,
        node: NodeId,
        parent: Option<NodeId>,
        summary: &BranchSummary,
    ) -> Result<(), StoreError> {
        if parent.is_some() || !summary.valid_range(node, self) {
            return Err(StoreError::Validation(
                1,
                vec![GraphValidationError::InvalidBranchSummary(node)],
            ));
        }
        if self.branch_has_ancestor(summary.parent, node) {
            return Err(StoreError::BranchCycle {
                node,
                parent: summary.parent,
            });
        }
        Ok(())
    }

    fn apply_delete_with_summaries(
        &mut self,
        removed: &BTreeSet<NodeId>,
        op: UndoOp<N, E, P>,
    ) -> UndoOp<N, E, P> {
        let mut affected = BTreeSet::new();
        for &id in removed {
            let mut collect = |owner| {
                affected.insert(owner);
            };
            self.for_each_summary_for_target(id, &mut collect);
            self.for_each_branch_summary_child(id, &mut collect);
        }
        if let UndoOp::Delete {
            reparented_branches,
            ..
        } = &op
        {
            let parents: BTreeSet<_> = reparented_branches.iter().filter_map(|r| r.2).collect();
            for parent in parents {
                self.for_each_branch_summary_child(parent, &mut |owner| {
                    affected.insert(owner);
                });
            }
        }
        self.apply_redo_op(&op);
        let mut repairs = Vec::new();
        for node in affected.difference(removed).copied() {
            let before = self.graph.nodes[&node].branch_summary.as_ref().unwrap();
            let mut after = before.clone();
            after.targets.retain(|target| !removed.contains(target));
            // Deletion is infallible. Detach a range split by a promoted child.
            let after = after.valid_range(node, self).then_some(after);
            if after.as_ref() != Some(before) {
                repairs.push(UndoOp::SetBranchSummary {
                    node,
                    before: Some(before.clone()),
                    after,
                });
            }
        }
        self.apply_summary_repairs(op, repairs)
    }

    pub(super) fn exec_reparent_branch(
        &mut self,
        node_id: NodeId,
        new_parent: Option<NodeId>,
        new_order: i64,
        side: Option<BranchSide>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let node = self
            .graph
            .nodes
            .get(&node_id)
            .ok_or(StoreError::MissingNode(node_id))?;
        if new_parent.is_some() && node.branch_summary.is_some() {
            return Err(StoreError::Validation(
                1,
                vec![GraphValidationError::InvalidBranchSummary(node_id)],
            ));
        }
        let old_parent = node.branch_parent;
        let old_order = node.sibling_order;
        let old_side = node.branch_side;
        let new_side = side.unwrap_or(old_side);
        if old_parent == new_parent && old_order == new_order && old_side == new_side {
            return Ok(None);
        }
        if let Some(parent_id) = new_parent {
            if !self.graph.nodes.contains_key(&parent_id) {
                return Err(StoreError::MissingNode(parent_id));
            }
            if self.branch_has_ancestor(parent_id, node_id) {
                return Err(StoreError::BranchCycle {
                    node: node_id,
                    parent: parent_id,
                });
            }
        }
        let op = UndoOp::ReparentBranch {
            node: node_id,
            old_parent,
            old_order,
            old_side,
            new_parent,
            new_order,
            new_side,
        };
        let parents = old_parent
            .into_iter()
            .chain(new_parent.filter(|_| new_parent != old_parent));
        self.apply_branch_edit(op, parents, Some(node_id)).map(Some)
    }

    // Check the updated index before publishing any history or revisions. Defer
    // all repairs until every affected range has passed, even for overlapping ranges.
    fn apply_branch_edit(
        &mut self,
        op: UndoOp<N, E, P>,
        parents: impl IntoIterator<Item = NodeId>,
        moved: Option<NodeId>,
    ) -> Result<UndoOp<N, E, P>, StoreError> {
        self.apply_redo_op(&op);
        let mut repairs = Vec::new();
        for parent in parents {
            let Some(owners) = self.index.summary_children_by_parent.get(&parent) else {
                continue;
            };
            for &node in owners {
                let summary = self.graph.nodes[&node].branch_summary.as_ref().unwrap();
                if summary.valid_range(node, self) {
                    continue;
                }
                let mut after = summary.clone();
                after.targets.retain(|&id| Some(id) != moved);
                if after.targets.len() == summary.targets.len()
                    || (!after.targets.is_empty() && !after.valid_range(node, self))
                {
                    self.apply_undo_op(&op);
                    return Err(StoreError::InvalidSummary(node));
                }
                repairs.push(UndoOp::SetBranchSummary {
                    node,
                    before: Some(summary.clone()),
                    after: (!after.targets.is_empty()).then_some(after),
                });
            }
        }
        Ok(self.apply_summary_repairs(op, repairs))
    }

    fn apply_summary_repairs(
        &mut self,
        op: UndoOp<N, E, P>,
        mut repairs: Vec<UndoOp<N, E, P>>,
    ) -> UndoOp<N, E, P> {
        if repairs.is_empty() {
            return op;
        }
        for repair in &repairs {
            self.apply_redo_op(repair);
        }
        repairs.insert(0, op);
        UndoOp::Batch {
            ops: repairs,
            revisions: super::history::RevisionChanges {
                topology: true,
                ..Default::default()
            },
        }
    }

    pub(super) fn exec_reorder_siblings(
        &mut self,
        parent: Option<NodeId>,
        ordered_nodes: Vec<NodeId>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if let Some(pid) = parent
            && !self.graph.nodes.contains_key(&pid)
        {
            return Err(StoreError::MissingNode(pid));
        }
        let mut records = Vec::with_capacity(ordered_nodes.len());
        let mut seen = FxHashSet::default();
        let mut any_changed = false;
        for (idx, node_id) in ordered_nodes.into_iter().enumerate() {
            if !seen.insert(node_id) {
                continue;
            }
            let node = self
                .graph
                .nodes
                .get(&node_id)
                .ok_or(StoreError::MissingNode(node_id))?;
            if node.branch_parent != parent || node.branch_summary.is_some() {
                continue;
            }
            let next_order = (idx as i64) * 10;
            if node.sibling_order != next_order {
                any_changed = true;
            }
            records.push((node_id, node.sibling_order, next_order));
        }
        if !any_changed || records.is_empty() {
            return Ok(None);
        }
        let op = UndoOp::ReorderSiblings { parent, records };
        self.apply_branch_edit(op, parent, None).map(Some)
    }

    pub(super) fn exec_set_container(
        &mut self,
        node_id: NodeId,
        new_container: Option<NodeId>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let before = self
            .graph
            .nodes
            .get(&node_id)
            .ok_or(StoreError::MissingNode(node_id))?
            .container;
        if before == new_container {
            return Ok(None);
        }
        if let Some(cid) = new_container {
            if !self.graph.nodes.contains_key(&cid) {
                return Err(StoreError::MissingNode(cid));
            }
            if self.container_has_ancestor(cid, node_id) {
                return Err(StoreError::ContainerCycle {
                    node: node_id,
                    container: cid,
                });
            }
        }
        let op = UndoOp::SetContainer {
            node: node_id,
            before,
            after: new_container,
        };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    pub(super) fn exec_set_branch_offset(
        &mut self,
        node: NodeId,
        after: CanvasPoint,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if !after.is_finite() {
            return Err(StoreError::InvalidGeometry);
        }
        let record = self
            .graph
            .nodes
            .get_mut(&node)
            .ok_or(StoreError::MissingNode(node))?;
        let before = record.branch_offset;
        if before == after {
            return Ok(None);
        }
        record.branch_offset = after;
        Ok(Some(UndoOp::SetBranchOffset {
            node,
            before,
            after,
        }))
    }

    pub(super) fn exec_set_branch_layout(
        &mut self,
        node: NodeId,
        after: Option<BranchLayoutMode>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let record = self
            .graph
            .nodes
            .get_mut(&node)
            .ok_or(StoreError::MissingNode(node))?;
        let before = record.branch_layout;
        if before == after {
            return Ok(None);
        }
        record.branch_layout = after;
        Ok(Some(UndoOp::SetBranchLayout {
            node,
            before,
            after,
        }))
    }

    pub(super) fn exec_set_branch_side_locked(
        &mut self,
        node: NodeId,
        after: bool,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let record = self
            .graph
            .nodes
            .get_mut(&node)
            .ok_or(StoreError::MissingNode(node))?;
        let before = record.branch_side_locked;
        if before == after {
            return Ok(None);
        }
        record.branch_side_locked = after;
        Ok(Some(UndoOp::SetBranchSideLocked {
            node,
            before,
            after,
        }))
    }

    pub(super) fn exec_set_collapsed(
        &mut self,
        node_id: NodeId,
        collapsed: bool,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let before = self
            .graph
            .nodes
            .get(&node_id)
            .ok_or(StoreError::MissingNode(node_id))?
            .collapsed;
        if before == collapsed {
            return Ok(None);
        }
        let op = UndoOp::SetCollapsed {
            node: node_id,
            before,
            after: collapsed,
        };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    fn collect_node_changes<T>(
        &self,
        nodes: impl IntoIterator<Item = NodeId>,
        record: impl Fn(&Node<N>) -> Option<T>,
    ) -> Result<Vec<T>, StoreError> {
        let mut seen = FxHashSet::default();
        let mut records = Vec::new();
        for id in nodes {
            if seen.insert(id) {
                let node = self
                    .graph
                    .nodes
                    .get(&id)
                    .ok_or(StoreError::MissingNode(id))?;
                records.extend(record(node));
            }
        }
        Ok(records)
    }

    pub(super) fn exec_set_nodes_muted(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        muted: bool,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let nodes =
            self.collect_node_changes(nodes, |node| (node.muted != muted).then_some(node.id))?;
        if nodes.is_empty() {
            return Ok(None);
        }
        let op = UndoOp::SetNodesMuted { nodes, muted };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    pub(super) fn exec_set_nodes_locked(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        locked: bool,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let allowed = Some(!locked);
        let before = self.collect_node_changes(nodes, |node| {
            (node.draggable != allowed || node.resizable != allowed).then_some(NodeLockState {
                node: node.id,
                draggable: node.draggable,
                resizable: node.resizable,
            })
        })?;
        if before.is_empty() {
            return Ok(None);
        }
        let op = UndoOp::SetNodesLocked { before, locked };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    pub(super) fn exec_connect_with_data(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        data: E,
    ) -> ExecResult<(EdgeId, Vec<EdgeId>), N, E, P> {
        let (src, dst, replaced_ids) = self.resolve_connection(a, b, kind, None)?;
        let added = self.new_connection_edge(src, dst, kind, data);
        let id = added.id;
        let op = self.exec_insert_connection(added, &replaced_ids);
        Ok(((id, replaced_ids), op))
    }

    pub(super) fn new_connection_edge(
        &self,
        src: ConnectionEndpoint,
        dst: ConnectionEndpoint,
        kind: EdgeKind,
        data: E,
    ) -> Edge<E> {
        let mut added =
            Edge::with_anchors(src.node, src.anchor, dst.node, dst.anchor, data).with_kind(kind);
        if let Some(route) = self.default_edge_route {
            added.route = route;
        }
        if let Some(marker) = self.default_edge_source_marker {
            added.source_marker = marker;
        }
        if let Some(marker) = self.default_edge_target_marker {
            added.target_marker = marker;
        }
        added
    }

    pub(super) fn resolve_connection(
        &self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        ignoring_edge: Option<EdgeId>,
    ) -> Result<(ConnectionEndpoint, ConnectionEndpoint, Vec<EdgeId>), StoreError> {
        match self.evaluate_connection(a, b, kind, ignoring_edge) {
            ConnectionDecision::Allowed {
                source,
                target,
                replaced_edges,
            } => Ok((source, target, replaced_edges)),
            ConnectionDecision::Rejected(reason) => Err(reason.into()),
        }
    }

    /// Inserts an edge whose endpoints and replacements have already been validated.
    pub(super) fn exec_insert_connection(
        &mut self,
        added: Edge<E>,
        replaced: &[EdgeId],
    ) -> UndoOp<N, E, P> {
        let removed = replaced
            .iter()
            .filter_map(|id| self.graph.edges.get(id).cloned())
            .collect();
        let op = UndoOp::Connect { added, removed };
        self.apply_redo_op(&op);
        op
    }

    pub(super) fn exec_reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        target: ConnectionEndpoint,
    ) -> OptExecResult<Vec<EdgeId>, N, E, P> {
        if self.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        let edge_facts = self.edge(edge_id).ok_or(StoreError::MissingEdge(edge_id))?;
        if !self.policy.edge_reconnectable(&edge_facts, endpoint) {
            return Err(StoreError::ReconnectNotAllowed {
                edge: edge_id,
                endpoint,
            });
        }
        let old_source = edge_facts.source;
        let old_source_anchor = edge_facts.source_anchor;
        let old_target = edge_facts.target;
        let old_target_anchor = edge_facts.target_anchor;
        let kind = edge_facts.kind;
        let (a, b) = match endpoint {
            EdgeEndpoint::Source => (
                target,
                ConnectionEndpoint::new(old_target, old_target_anchor),
            ),
            EdgeEndpoint::Target => (
                ConnectionEndpoint::new(old_source, old_source_anchor),
                target,
            ),
        };
        let (src, dst, replaced_ids) = self.resolve_connection(a, b, kind, Some(edge_id))?;
        if src.node == old_source
            && src.anchor == old_source_anchor
            && dst.node == old_target
            && dst.anchor == old_target_anchor
            && replaced_ids.is_empty()
        {
            return Ok((Vec::new(), None));
        }
        let removed: Vec<Edge<E>> = replaced_ids
            .iter()
            .filter_map(|eid| self.graph.edges.get(eid).cloned())
            .collect();
        let op = UndoOp::Reconnect {
            edge: edge_id,
            old_source,
            old_source_anchor,
            old_target,
            old_target_anchor,
            new_source: src.node,
            new_source_anchor: src.anchor,
            new_target: dst.node,
            new_target_anchor: dst.anchor,
            removed,
        };
        self.apply_redo_op(&op);
        Ok((replaced_ids, Some(op)))
    }

    pub(super) fn exec_disconnect(&mut self, edge_id: EdgeId) -> ExecResult<Edge<E>, N, E, P> {
        let Some(edge) = self.graph.edges.get(&edge_id).cloned() else {
            return Err(StoreError::MissingEdge(edge_id));
        };
        let op = UndoOp::RemoveEdge(edge.clone());
        self.apply_redo_op(&op);
        Ok((edge, op))
    }

    pub(super) fn exec_set_edge_route(
        &mut self,
        edge_id: EdgeId,
        route: EdgeRoute,
        waypoints: Option<Vec<CanvasPoint>>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if !route.is_valid()
            || waypoints
                .as_ref()
                .is_some_and(|wps| wps.iter().any(|p| !p.is_finite()))
        {
            return Err(StoreError::InvalidGeometry);
        }
        let edge = self
            .graph
            .edges
            .get(&edge_id)
            .ok_or(StoreError::MissingEdge(edge_id))?;
        let before_route = edge.route;
        let before_waypoints = edge.waypoints.clone();
        let after_waypoints = waypoints.unwrap_or_else(|| before_waypoints.clone());
        if before_route == route && before_waypoints == after_waypoints {
            return Ok(None);
        }
        let op = UndoOp::SetEdgeRoute {
            edge: edge_id,
            before_route,
            before_waypoints,
            after_route: route,
            after_waypoints,
        };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    pub(super) fn exec_delete(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) -> (ChangeSummary, Option<UndoOp<N, E, P>>) {
        let removable_nodes: BTreeSet<NodeId> = nodes
            .into_iter()
            .filter(|&id| {
                self.node(id)
                    .is_some_and(|n| self.policy.node_deletable(&n))
            })
            .collect();
        let mut removable_edges: BTreeSet<EdgeId> = edges
            .into_iter()
            .filter(|&id| {
                self.edge(id)
                    .is_some_and(|e| self.policy.edge_deletable(&e))
            })
            .collect();
        for &nid in &removable_nodes {
            if let Some(incident) = self.index.node_edges.get(&nid) {
                removable_edges.extend(incident.iter().copied());
            }
        }
        if removable_nodes.is_empty() && removable_edges.is_empty() {
            return (ChangeSummary::default(), None);
        }

        let mut reparented_branches = Vec::new();
        let mut reparented_containers = Vec::new();
        let mut children = BTreeSet::new();
        for &parent in &removable_nodes {
            self.for_each_branch_child(Some(parent), &mut |id| {
                children.insert(id);
            });
            self.for_each_container_child(parent, &mut |id| {
                children.insert(id);
            });
        }
        for nid in children {
            let node = &self.graph.nodes[&nid];
            if removable_nodes.contains(&nid) {
                continue;
            }
            if let Some(bp) = node.branch_parent
                && removable_nodes.contains(&bp)
            {
                // Promote to nearest surviving ancestor.
                let mut ancestor = self.graph.nodes.get(&bp).and_then(|n| n.branch_parent);
                let mut visited = FxHashSet::from_iter([nid]);
                while let Some(a) = ancestor {
                    if !visited.insert(a) {
                        ancestor = None;
                        break;
                    }
                    if !removable_nodes.contains(&a) {
                        break;
                    }
                    ancestor = self.graph.nodes.get(&a).and_then(|n| n.branch_parent);
                }
                reparented_branches.push((nid, Some(bp), ancestor));
            }
            if let Some(cid) = node.container
                && removable_nodes.contains(&cid)
            {
                let mut ancestor = self.graph.nodes.get(&cid).and_then(|n| n.container);
                let mut visited = FxHashSet::from_iter([nid]);
                while let Some(a) = ancestor {
                    if !visited.insert(a) {
                        ancestor = None;
                        break;
                    }
                    if !removable_nodes.contains(&a) {
                        break;
                    }
                    ancestor = self.graph.nodes.get(&a).and_then(|n| n.container);
                }
                reparented_containers.push((nid, Some(cid), ancestor));
            }
        }

        let mut deleted_nodes = Vec::with_capacity(removable_nodes.len());
        let mut deleted_ports = Vec::new();
        for &nid in &removable_nodes {
            if let Some(node) = self.graph.nodes.get(&nid) {
                deleted_nodes.push(node.clone());
            }
            if let Some(pids) = self.index.node_ports.get(&nid) {
                for &pid in pids {
                    if let Some(port) = self.graph.ports.get(&pid) {
                        deleted_ports.push(port.clone());
                    }
                }
            }
        }
        let deleted_edges: Vec<Edge<E>> = removable_edges
            .iter()
            .filter_map(|eid| self.graph.edges.get(eid).cloned())
            .collect();

        let summary = ChangeSummary {
            changed: true,
            added_edges: Vec::new(),
            removed_edges: deleted_edges.iter().map(|e| e.id).collect(),
            removed_nodes: deleted_nodes.iter().map(|n| n.id).collect(),
        };
        let op = UndoOp::Delete {
            nodes: deleted_nodes,
            ports: deleted_ports,
            edges: deleted_edges,
            reparented_branches,
            reparented_containers,
        };
        let op = self.apply_delete_with_summaries(&removable_nodes, op);
        (summary, Some(op))
    }
}

impl<N, E, P> GraphStore<N, E, P> {
    pub(super) fn branch_has_ancestor(&self, node: NodeId, ancestor: NodeId) -> bool {
        let mut cur = Some(node);
        let mut seen = FxHashSet::default();
        while let Some(id) = cur {
            if id == ancestor {
                return true;
            }
            if !seen.insert(id) {
                break;
            }
            cur = self.graph.nodes.get(&id).and_then(Node::hierarchy_parent);
        }
        false
    }

    fn container_has_ancestor(&self, node: NodeId, ancestor: NodeId) -> bool {
        let mut cur = Some(node);
        let mut seen = FxHashSet::default();
        while let Some(id) = cur {
            if id == ancestor {
                return true;
            }
            if !seen.insert(id) {
                break;
            }
            cur = self.graph.nodes.get(&id).and_then(|n| n.container);
        }
        false
    }
}

impl<N: Clone, E: Clone + Default, P: Clone> GraphStore<N, E, P> {
    /// Connects two endpoints using `E::default()`.
    pub fn connect(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        self.connect_with_data(a, b, kind, E::default())
    }

    /// Convenience helper for connecting two typed ports.
    pub fn connect_ports(
        &mut self,
        a: PortId,
        b: PortId,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        let pa = self
            .graph
            .ports
            .get(&a)
            .ok_or(StoreError::MissingPort(a))?
            .node;
        let pb = self
            .graph
            .ports
            .get(&b)
            .ok_or(StoreError::MissingPort(b))?
            .node;
        self.connect(
            ConnectionEndpoint::port(pa, a),
            ConnectionEndpoint::port(pb, b),
            EdgeKind::Flow,
        )
    }

    /// Convenience helper for connecting two nodes with a floating edge (zero ports required).
    pub fn connect_nodes(
        &mut self,
        source: NodeId,
        target: NodeId,
        kind: EdgeKind,
    ) -> Result<(EdgeId, Vec<EdgeId>), StoreError> {
        self.connect(
            ConnectionEndpoint::floating(source),
            ConnectionEndpoint::floating(target),
            kind,
        )
    }
}
