use std::collections::{BTreeMap, BTreeSet};

use crate::geometry::CanvasPoint;
use crate::ids::{EdgeId, NodeId, PortId};
use crate::model::{Edge, EdgeAnchor, EdgeLabelPlacement, valid_origin};

use super::history::{RevisionBump, UndoOp};
use super::{CommitError, GraphClipboard, GraphStore, PasteOutcome, StoreError};

impl<N, E, P> Default for GraphClipboard<N, E, P> {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            ports: Vec::new(),
            edges: Vec::new(),
            paste_count: 0,
        }
    }
}

impl<N, E, P> GraphClipboard<N, E, P> {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

impl<N, E, P> GraphStore<N, E, P> {
    #[must_use]
    pub fn has_clipboard(&self) -> bool {
        self.clipboard.as_ref().is_some_and(|c| !c.is_empty())
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Captures a standalone [`GraphClipboard`] snapshot of `nodes`, their ports, internal branch &
    /// container links, and internal edges.
    #[must_use]
    pub fn copy_subgraph(
        &self,
        nodes: impl IntoIterator<Item = NodeId>,
    ) -> GraphClipboard<N, E, P> {
        let source_nodes: BTreeSet<NodeId> = nodes
            .into_iter()
            .filter(|id| self.graph.nodes.contains_key(id))
            .collect();
        if source_nodes.is_empty() {
            return GraphClipboard::default();
        }
        let mut copied_nodes = Vec::with_capacity(source_nodes.len());
        let mut copied_ports = Vec::new();
        for &nid in &source_nodes {
            if let Some(node) = self.graph.nodes.get(&nid) {
                let mut cloned = node.clone();
                if let Some(summary) = &mut cloned.branch_summary {
                    summary
                        .targets
                        .retain(|target| source_nodes.contains(target));
                    if !source_nodes.contains(&summary.parent) || summary.targets.is_empty() {
                        cloned.branch_summary = None;
                    }
                }
                copied_nodes.push(cloned);
            }
            if let Some(pids) = self.index.node_ports.get(&nid) {
                for &pid in pids {
                    if let Some(port) = self.graph.ports.get(&pid) {
                        copied_ports.push(port.clone());
                    }
                }
            }
        }
        // Trimming the only concrete wing can make a previously skipped sibling
        // a gap. Preserve the copied cards but detach invalid summary ranges
        // before cut can commit the deletion. Paste preserves ID tie breaks.
        if copied_nodes.iter().any(|n| n.branch_summary.is_some()) {
            let mut fragment: crate::Graph<N, (), ()> = crate::Graph::new();
            fragment
                .nodes
                .extend(copied_nodes.drain(..).map(|n| (n.id, n)));
            let invalid: Vec<_> = fragment
                .nodes
                .values()
                .filter(|n| {
                    n.branch_summary
                        .as_ref()
                        .is_some_and(|s| !s.valid_range(n.id, &fragment))
                })
                .map(|n| n.id)
                .collect();
            for owner in invalid {
                fragment.nodes.get_mut(&owner).unwrap().branch_summary = None;
            }
            copied_nodes.extend(fragment.nodes.into_values());
        }
        let mut candidate_edges = BTreeSet::new();
        for &nid in &source_nodes {
            if let Some(eids) = self.index.node_edges.get(&nid) {
                candidate_edges.extend(eids.iter().copied());
            }
        }
        let copied_edges: Vec<Edge<E>> = candidate_edges
            .into_iter()
            .filter_map(|eid| self.graph.edges.get(&eid))
            .filter(|e| source_nodes.contains(&e.source) && source_nodes.contains(&e.target))
            .cloned()
            .collect();
        GraphClipboard {
            nodes: copied_nodes,
            ports: copied_ports,
            edges: copied_edges,
            paste_count: 0,
        }
    }

    /// Imports a host-provided [`GraphClipboard`] as one undo step, preserving internal
    /// branch/container links and offsetting by `step_offset * (paste_count + 1)`.
    pub fn paste_subgraph(
        &mut self,
        clipboard: &mut GraphClipboard<N, E, P>,
        step_offset: CanvasPoint,
    ) -> Result<(Vec<NodeId>, Vec<EdgeId>), StoreError> {
        if !step_offset.is_finite() {
            return Err(StoreError::InvalidGeometry);
        }
        let originals: BTreeSet<_> = clipboard.nodes.iter().map(|n| n.id).collect();
        let owners: BTreeMap<_, _> = clipboard.ports.iter().map(|p| (p.id, p.node)).collect();
        let mut edges = BTreeSet::new();
        for edge in &clipboard.edges {
            if !edges.insert(edge.id) {
                return Err(StoreError::InvalidGeometry);
            }
            for (id, anchor) in [
                (edge.source, edge.source_anchor),
                (edge.target, edge.target_anchor),
            ] {
                if !originals.contains(&id) {
                    return Err(StoreError::MissingNode(id));
                }
                if let EdgeAnchor::Port(port) = anchor
                    && owners.get(&port) != Some(&id)
                {
                    return Err(StoreError::MissingPort(port));
                }
            }
        }
        if let Some(p) = clipboard
            .ports
            .iter()
            .find(|p| !originals.contains(&p.node))
        {
            return Err(StoreError::MissingNode(p.node));
        }
        if clipboard.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let step = (clipboard.paste_count.saturating_add(1)) as f32;
        let offset = CanvasPoint::new(step_offset.x * step, step_offset.y * step);
        if !offset.is_finite() {
            return Err(StoreError::InvalidGeometry);
        }

        let mut node_map: BTreeMap<NodeId, NodeId> = BTreeMap::new();
        let mut port_map: BTreeMap<PortId, PortId> = BTreeMap::new();
        let mut new_nodes = Vec::with_capacity(clipboard.nodes.len());
        let mut new_ports = Vec::with_capacity(clipboard.ports.len());
        let mut new_edges = Vec::with_capacity(clipboard.edges.len());

        // Preserve ID tie breaks regardless of clipboard traversal order.
        let mut ids: Vec<_> = clipboard.nodes.iter().map(|_| NodeId::new()).collect();
        ids.sort_unstable();
        node_map.extend(originals.into_iter().zip(ids));
        if node_map.len() != clipboard.nodes.len() {
            return Err(StoreError::InvalidGeometry);
        }
        for src_node in &clipboard.nodes {
            if (src_node.branch_parent.is_some() && src_node.branch_summary.is_some())
                || !src_node.pos.is_finite()
                || !src_node.branch_offset.is_finite()
                || !valid_origin(src_node.origin)
                || !src_node.sizing.is_valid()
                || !src_node.extent.is_valid()
            {
                return Err(StoreError::InvalidGeometry);
            }
            let next_pos = src_node.pos.offset(offset);
            if !next_pos.is_finite() {
                return Err(StoreError::InvalidGeometry);
            }
            let new_nid = node_map[&src_node.id];
            let mut cloned = src_node.clone();
            cloned.id = new_nid;
            cloned.pos = next_pos;
            if let Some(style) = &mut cloned.branch_connector
                && let Some(route) = style.route
            {
                style.route = Some(
                    route
                        .translated(offset)
                        .ok_or(StoreError::InvalidGeometry)?,
                );
            }
            new_nodes.push(cloned);
        }
        // Remap internal branch_parent and container links; clear external ones.
        for node in &mut new_nodes {
            node.branch_parent = node.branch_parent.and_then(|p| node_map.get(&p).copied());
            node.container = node.container.and_then(|c| node_map.get(&c).copied());
            if let Some(summary) = &mut node.branch_summary {
                summary.parent = *node_map
                    .get(&summary.parent)
                    .ok_or(StoreError::MissingNode(summary.parent))?;
                for target in &mut summary.targets {
                    *target = *node_map
                        .get(target)
                        .ok_or(StoreError::MissingNode(*target))?;
                }
            }
        }
        let mut seen_port_keys: BTreeSet<(NodeId, String)> = BTreeSet::new();
        for src_port in &clipboard.ports {
            let new_owner = node_map[&src_port.node];
            if port_map.contains_key(&src_port.id)
                || src_port.key.trim().is_empty()
                || !seen_port_keys.insert((new_owner, src_port.key.clone()))
            {
                return Err(StoreError::InvalidGeometry);
            }
            let mut cloned = src_port.clone();
            let new_pid = PortId::new();
            cloned.id = new_pid;
            cloned.node = new_owner;
            port_map.insert(src_port.id, new_pid);
            new_ports.push(cloned);
        }

        for src_edge in &clipboard.edges {
            let new_source = node_map[&src_edge.source];
            let new_target = node_map[&src_edge.target];
            let remap = |anchor| match anchor {
                EdgeAnchor::Port(pid) => EdgeAnchor::Port(port_map[&pid]),
                other => other,
            };
            let new_src_anchor = remap(src_edge.source_anchor);
            let new_dst_anchor = remap(src_edge.target_anchor);
            if !src_edge.route.is_valid()
                || src_edge
                    .interaction_width
                    .is_some_and(|w| !w.is_finite() || w <= 0.0)
            {
                return Err(StoreError::InvalidGeometry);
            }
            let mut cloned = src_edge.clone();
            cloned.route = cloned
                .route
                .translated(offset)
                .ok_or(StoreError::InvalidGeometry)?;
            if let EdgeLabelPlacement::CanvasPoint(point) = &mut cloned.label_placement {
                *point = point.offset(offset);
            }
            for label in &mut cloned.extra_labels {
                if let EdgeLabelPlacement::CanvasPoint(point) = &mut label.placement {
                    *point = point.offset(offset);
                }
                if !label.is_valid() {
                    return Err(StoreError::InvalidGeometry);
                }
            }
            if !cloned.label_placement.is_valid() {
                return Err(StoreError::InvalidGeometry);
            }
            for wp in &mut cloned.waypoints {
                let next = wp.offset(offset);
                if !next.is_finite() {
                    return Err(StoreError::InvalidGeometry);
                }
                *wp = next;
            }
            cloned.id = EdgeId::new();
            cloned.source = new_source;
            cloned.target = new_target;
            cloned.source_anchor = new_src_anchor;
            cloned.target_anchor = new_dst_anchor;
            new_edges.push(cloned);
        }

        let new_node_ids = new_nodes.iter().map(|n| n.id).collect();
        let new_edge_ids = new_edges.iter().map(|e| e.id).collect();
        let mut fragment = crate::Graph::new();
        fragment
            .nodes
            .extend(new_nodes.into_iter().map(|n| (n.id, n)));
        fragment
            .ports
            .extend(new_ports.into_iter().map(|p| (p.id, p)));
        fragment
            .edges
            .extend(new_edges.into_iter().map(|e| (e.id, e)));
        if let Err(errors) = fragment.validate() {
            return Err(StoreError::Validation(errors.len(), errors));
        }
        let op = UndoOp::AddSubgraph {
            nodes: fragment.nodes.into_values().collect(),
            ports: fragment.ports.into_values().collect(),
            edges: fragment.edges.into_values().collect(),
        };
        self.apply_redo_op(&op);
        self.push_undo_op(op, None);
        self.bump_revision(RevisionBump::Topology);
        clipboard.paste_count = clipboard.paste_count.saturating_add(1);
        Ok((new_node_ids, new_edge_ids))
    }

    pub fn copy_to_clipboard(&mut self, nodes: impl IntoIterator<Item = NodeId>) -> bool {
        let clip = self.copy_subgraph(nodes);
        if clip.is_empty() {
            return false;
        }
        self.clipboard = Some(clip);
        true
    }

    /// Pastes the internal clipboard using a fixed step. Only successful pastes advance its count.
    pub fn paste_from_clipboard(&mut self, step: CanvasPoint) -> PasteOutcome {
        if self.policy.is_read_only() {
            return PasteOutcome::Rejected(CommitError::ReadOnly);
        }
        let Some(mut clip) = self.clipboard.take() else {
            return PasteOutcome::Empty;
        };
        let result = self.paste_subgraph(&mut clip, step);
        self.clipboard = Some(clip);
        match result {
            Ok((nodes, _)) if nodes.is_empty() => PasteOutcome::Empty,
            Ok((nodes, edges)) => PasteOutcome::Inserted { nodes, edges },
            Err(error) => PasteOutcome::Rejected(error.into()),
        }
    }

    pub fn duplicate_nodes(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        offset: CanvasPoint,
    ) -> Result<(Vec<NodeId>, Vec<EdgeId>), StoreError> {
        if self.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        let mut clip = self.copy_subgraph(nodes);
        self.paste_subgraph(&mut clip, offset)
    }
}
