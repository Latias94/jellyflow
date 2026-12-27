use std::collections::BTreeSet;

use rustc_hash::FxHashSet;

use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{
    BranchConnectorStyle, BranchLayoutMode, BranchSide, BranchSummary, Edge, EdgeAnchor,
    EdgeEndpoint, EdgeKind, EdgeLabelPlacement, EdgeRoute, GraphValidationError, Node, NodeSizing,
    Port, valid_origin,
};
use crate::policy::{ConnectionDecision, ConnectionEndpoint, ConnectionRejection};

use super::history::{RevisionBump, UndoOp};
use super::{ChangeSummary, GraphSource, GraphStore, StoreError};

/// Explicit waypoints win. Entering an arc clears implicit waypoints, while editing
/// an existing arc or switching to another route preserves them.
#[must_use]
pub fn resolve_edge_route_update(
    current: EdgeRoute,
    next: EdgeRoute,
    waypoints: Option<Vec<CanvasPoint>>,
    current_waypoints: &[CanvasPoint],
) -> Vec<CanvasPoint> {
    waypoints.unwrap_or_else(|| {
        if matches!(next, EdgeRoute::Arc { .. }) && !matches!(current, EdgeRoute::Arc { .. }) {
            Vec::new()
        } else {
            current_waypoints.to_vec()
        }
    })
}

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
        self.transaction(|tx| tx.add_node_with_ports(node, ports))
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

    /// Mutates an edge's typed payload directly in place as one undo step.
    /// Increments only `revisions.content` (avoiding full spatial/routing view resync).
    pub fn update_edge_data<R>(
        &mut self,
        edge: EdgeId,
        f: impl FnOnce(&mut E) -> R,
    ) -> Result<R, StoreError> {
        let (out, op) = self.exec_update_edge_data(edge, f)?;
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Content);
        Ok(out)
    }

    /// Mutates an edge's typed payload while coalescing consecutive edits with the same `coalesce_key`.
    pub fn update_edge_data_coalesced<R>(
        &mut self,
        edge: EdgeId,
        coalesce_key: impl Into<String>,
        f: impl FnOnce(&mut E) -> R,
    ) -> Result<R, StoreError> {
        let key = coalesce_key.into();
        let (out, op) = self.exec_update_edge_data(edge, f)?;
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

    /// Sets the paint order of several nodes as one undoable change.
    pub fn set_nodes_z_index(
        &mut self,
        indices: impl IntoIterator<Item = (NodeId, i32)>,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_nodes_z_index(indices))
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
        self.transaction(|tx| tx.reparent_branch(node, parent, sibling_order, side))
    }

    pub fn reorder_siblings(
        &mut self,
        parent: Option<NodeId>,
        ordered_nodes: Vec<NodeId>,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.reorder_siblings(parent, ordered_nodes))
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

    pub fn set_container_collapsed(
        &mut self,
        node: NodeId,
        collapsed: bool,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_container_collapsed(node, collapsed))
    }

    /// Sets the application bypass flag on all specified nodes in one undo step.
    pub fn set_nodes_muted(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        muted: bool,
    ) -> Result<bool, StoreError> {
        self.transaction(|tx| tx.set_nodes_muted(nodes, muted))
    }

    /// Toggles the drag and resize lock in one undo step.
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
        let ((id, replaced), op) = self.exec_connect_with_data(a, b, kind, data, false)?;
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
        let (replaced, op) = self.exec_reconnect(edge_id, endpoint, target, false)?;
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

    pub fn set_edge_label_placement(
        &mut self,
        edge: EdgeId,
        placement: EdgeLabelPlacement,
    ) -> Result<bool, StoreError> {
        let Some(op) = self.exec_set_edge_label_placement(edge, placement)? else {
            return Ok(false);
        };
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Geometry);
        Ok(true)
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
        self.transaction(|tx| Ok(tx.delete(nodes, edges)))
            .expect("deletion repairs affected summaries")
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
            || !node.sizing.fits_at(node.pos, node.origin)
            || !node.extent.is_valid()
        {
            return Err(StoreError::InvalidGeometry);
        }
        let id = node.id;
        if self.graph.nodes.contains_key(&id) {
            return Err(StoreError::DuplicateNode(id));
        }
        if let Some(summary) = &node.branch_summary {
            self.validate_summary_parent(id, node.branch_parent, summary)?;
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
            if !port.valid_fallback_ratio() {
                return Err(StoreError::Validation(
                    1,
                    vec![GraphValidationError::InvalidPortFallbackRatio(port.id)],
                ));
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

        let op = UndoOp::AddSubgraph {
            nodes: vec![node],
            ports: prepared_ports,
            edges: Vec::new(),
        };
        self.apply_redo_op(&op);
        Ok((id, op))
    }

    pub(super) fn exec_add_port(&mut self, port: Port<P>) -> ExecResult<PortId, N, E, P> {
        if !self.graph.nodes.contains_key(&port.node) {
            return Err(StoreError::MissingNode(port.node));
        }
        if self.graph.ports.contains_key(&port.id) {
            return Err(StoreError::DuplicatePort(port.id));
        }
        if !port.valid_fallback_ratio() {
            return Err(StoreError::Validation(
                1,
                vec![GraphValidationError::InvalidPortFallbackRatio(port.id)],
            ));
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
        let mut after = entry.data.clone();
        let out = f(&mut after);
        let before = std::mem::replace(&mut entry.data, after.clone());
        Ok((
            out,
            UndoOp::UpdateNodeData {
                node,
                before,
                after,
            },
        ))
    }

    pub(super) fn exec_update_edge_data<R>(
        &mut self,
        edge: EdgeId,
        f: impl FnOnce(&mut E) -> R,
    ) -> ExecResult<R, N, E, P> {
        let entry = self
            .graph
            .edges
            .get_mut(&edge)
            .ok_or(StoreError::MissingEdge(edge))?;
        let mut after = entry.data.clone();
        let out = f(&mut after);
        let before = std::mem::replace(&mut entry.data, after.clone());
        Ok((
            out,
            UndoOp::UpdateEdgeData {
                edge,
                before,
                after,
            },
        ))
    }

    pub(super) fn exec_move_nodes(
        &mut self,
        moves: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let mut final_moves = std::collections::BTreeMap::new();
        for (id, pos) in moves {
            if !pos.is_finite() {
                return Err(StoreError::InvalidGeometry);
            }
            let node = self
                .graph
                .nodes
                .get(&id)
                .ok_or(StoreError::MissingNode(id))?;
            if !node.sizing.fits_at(pos, node.origin) {
                return Err(StoreError::InvalidGeometry);
            }
            final_moves.insert(id, (node.pos, pos));
        }
        let records: Vec<_> = final_moves
            .into_iter()
            .filter_map(|(id, (before, after))| (before != after).then_some((id, before, after)))
            .collect();
        if records.is_empty() {
            return Ok(None);
        }
        for &(id, _, after) in &records {
            if let Some(node) = self.graph.nodes.get_mut(&id) {
                node.pos = after;
            }
        }
        Ok(Some(UndoOp::MoveNodes(records)))
    }

    pub(super) fn exec_set_nodes_z_index(
        &mut self,
        indices: impl IntoIterator<Item = (NodeId, i32)>,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let mut final_indices = std::collections::BTreeMap::new();
        for (id, after) in indices {
            let before = self
                .graph
                .nodes
                .get(&id)
                .ok_or(StoreError::MissingNode(id))?
                .z_index;
            final_indices.insert(id, (before, after));
        }
        let records: Vec<_> = final_indices
            .into_iter()
            .filter_map(|(id, (before, after))| (before != after).then_some((id, before, after)))
            .collect();
        if records.is_empty() {
            return Ok(None);
        }
        let op = UndoOp::SetNodesZIndex(records);
        self.apply_redo_op(&op);
        Ok(Some(op))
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
            .ok_or(StoreError::MissingNode(id))?;
        if !sizing.fits_at(current.pos, current.origin) {
            return Err(StoreError::InvalidGeometry);
        }
        let current = current.sizing;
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

    pub(super) fn validate_summary_parent(
        &self,
        node: NodeId,
        parent: Option<NodeId>,
        summary: &BranchSummary,
    ) -> Result<(), StoreError> {
        if parent.is_some()
            || summary.parent == node
            || !self.graph.nodes.contains_key(&summary.parent)
        {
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
        self.apply_redo_op(&op);
        Ok(Some(op))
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
                records.push((node_id, node.sibling_order, next_order));
            }
        }
        if records.is_empty() {
            return Ok(None);
        }
        let op = UndoOp::ReorderSiblings { parent, records };
        self.apply_redo_op(&op);
        Ok(Some(op))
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

    pub(super) fn exec_set_container_collapsed(
        &mut self,
        node_id: NodeId,
        collapsed: bool,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        let before = self
            .graph
            .nodes
            .get(&node_id)
            .ok_or(StoreError::MissingNode(node_id))?
            .container_collapsed;
        if before == collapsed {
            return Ok(None);
        }
        let op = UndoOp::SetContainerCollapsed {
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
        let nodes =
            self.collect_node_changes(nodes, |node| (node.locked != locked).then_some(node.id))?;
        if nodes.is_empty() {
            return Ok(None);
        }
        let op = UndoOp::SetNodesLocked { nodes, locked };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    pub(super) fn exec_connect_with_data(
        &mut self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        data: E,
        remote: bool,
    ) -> ExecResult<(EdgeId, Vec<EdgeId>), N, E, P> {
        let (src, dst, replaced_ids) = self.resolve_connection_mode(a, b, kind, None, remote)?;
        self.default_edge_route
            .map_err(|()| StoreError::InvalidGeometry)?;
        let added = self.new_connection_edge(src, dst, kind, data);
        let id = added.id;
        let op = self.exec_insert_connection(added, &replaced_ids)?;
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
        if let Ok(Some(route)) = self.default_edge_route {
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

    pub(super) fn validate_endpoint(&self, endpoint: ConnectionEndpoint) -> Result<(), StoreError> {
        if !self.graph.nodes.contains_key(&endpoint.node) {
            return Err(StoreError::MissingNode(endpoint.node));
        }
        if !endpoint.anchor.is_valid() {
            return Err(StoreError::InvalidGeometry);
        }
        if let EdgeAnchor::Port(port) = endpoint.anchor {
            let record = self
                .graph
                .ports
                .get(&port)
                .ok_or(StoreError::MissingPort(port))?;
            if record.node != endpoint.node {
                return Err(ConnectionRejection::PortOwnerMismatch {
                    node: endpoint.node,
                    port,
                }
                .into());
            }
        }
        Ok(())
    }

    pub(super) fn resolve_connection_mode(
        &self,
        a: ConnectionEndpoint,
        b: ConnectionEndpoint,
        kind: EdgeKind,
        ignoring_edge: Option<EdgeId>,
        remote: bool,
    ) -> Result<(ConnectionEndpoint, ConnectionEndpoint, Vec<EdgeId>), StoreError> {
        if remote {
            self.validate_endpoint(a)?;
            self.validate_endpoint(b)?;
            return Ok((a, b, Vec::new()));
        }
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
    ) -> Result<UndoOp<N, E, P>, StoreError> {
        if self.graph.edges.contains_key(&added.id) {
            return Err(StoreError::DuplicateEdge(added.id));
        }
        self.validate_endpoint(ConnectionEndpoint::new(added.source, added.source_anchor))?;
        self.validate_endpoint(ConnectionEndpoint::new(added.target, added.target_anchor))?;
        if !added.route.is_valid()
            || !added.waypoints.iter().all(|p| p.is_finite())
            || !added.label_placement.is_valid()
            || !added.extra_labels.iter().all(crate::EdgeLabel::is_valid)
            || added
                .interaction_width
                .is_some_and(|width| !width.is_finite() || width <= 0.0)
        {
            return Err(StoreError::InvalidGeometry);
        }
        let removed = replaced
            .iter()
            .filter_map(|id| self.graph.edges.get(id).cloned())
            .collect();
        let op = UndoOp::Connect { added, removed };
        self.apply_redo_op(&op);
        Ok(op)
    }

    pub(super) fn exec_reconnect(
        &mut self,
        edge_id: EdgeId,
        endpoint: EdgeEndpoint,
        target: ConnectionEndpoint,
        remote: bool,
    ) -> OptExecResult<Vec<EdgeId>, N, E, P> {
        if !remote && self.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        let edge_facts = self.edge(edge_id).ok_or(StoreError::MissingEdge(edge_id))?;
        if !remote && !self.policy.edge_reconnectable(&edge_facts, endpoint) {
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
        let (src, dst, replaced_ids) =
            self.resolve_connection_mode(a, b, kind, Some(edge_id), remote)?;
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

    pub(super) fn exec_set_edge_extra_labels(
        &mut self,
        edge: EdgeId,
        labels: &[crate::EdgeLabel],
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if !labels.iter().all(crate::EdgeLabel::is_valid) {
            return Err(StoreError::InvalidGeometry);
        }
        let before = &self
            .graph
            .edges
            .get(&edge)
            .ok_or(StoreError::MissingEdge(edge))?
            .extra_labels;
        if before == labels {
            return Ok(None);
        }
        let op = UndoOp::SetEdgeExtraLabels {
            edge,
            before: before.clone(),
            after: labels.to_vec(),
        };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    pub(super) fn exec_translate_edge_extra_labels(
        &mut self,
        edge: EdgeId,
        delta: CanvasPoint,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if !delta.is_finite() {
            return Err(StoreError::InvalidGeometry);
        }
        let labels = &self
            .graph
            .edges
            .get(&edge)
            .ok_or(StoreError::MissingEdge(edge))?
            .extra_labels;
        let mut points = Vec::new();
        for (index, label) in labels.iter().enumerate() {
            if let EdgeLabelPlacement::CanvasPoint(before) = label.placement {
                let after = before + delta;
                if !after.is_finite() {
                    return Err(StoreError::InvalidGeometry);
                }
                if after != before {
                    points.push((index, label.text.clone(), before, after));
                }
            }
        }
        if points.is_empty() {
            return Ok(None);
        }
        let op = UndoOp::TranslateEdgeExtraLabels { edge, points };
        self.apply_redo_op(&op);
        Ok(Some(op))
    }

    pub(super) fn exec_set_edge_label_placement(
        &mut self,
        edge: EdgeId,
        placement: EdgeLabelPlacement,
    ) -> Result<Option<UndoOp<N, E, P>>, StoreError> {
        if !placement.is_valid() {
            return Err(StoreError::InvalidGeometry);
        }
        let before = self
            .graph
            .edges
            .get(&edge)
            .ok_or(StoreError::MissingEdge(edge))?
            .label_placement;
        if before == placement {
            return Ok(None);
        }
        let op = UndoOp::SetEdgeLabelPlacement {
            edge,
            before,
            after: placement,
        };
        self.apply_redo_op(&op);
        Ok(Some(op))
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
        let after_waypoints =
            resolve_edge_route_update(before_route, route, waypoints, &before_waypoints);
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
        remote: bool,
    ) -> (ChangeSummary, Option<UndoOp<N, E, P>>) {
        let removable_nodes: BTreeSet<NodeId> = nodes
            .into_iter()
            .filter(|&id| {
                self.node(id)
                    .is_some_and(|n| remote || self.policy.node_deletable(&n))
            })
            .collect();
        let mut removable_edges: BTreeSet<EdgeId> = edges
            .into_iter()
            .filter(|&id| {
                self.edge(id)
                    .is_some_and(|e| remote || self.policy.edge_deletable(&e))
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
        self.apply_redo_op(&op);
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
