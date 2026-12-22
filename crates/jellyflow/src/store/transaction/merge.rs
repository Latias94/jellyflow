use crate::ids::NodeId;
use crate::model::{EdgeAnchor, EdgeKind};
use crate::policy::ConnectionRejection;
use crate::store::history::UndoOp;
use crate::store::{
    GraphSource, GraphTransaction, MergeSelfLoopPolicy, MergeTopologyOptions, MergeTopologyReport,
    StoreError,
};

impl<N: Clone, E: Clone, P: Clone> GraphTransaction<'_, N, E, P> {
    /// Consumes a node while keeping the target payload and surviving edge identities.
    /// The explicit loop policy also applies to normally restricted interactive connections.
    pub fn merge_node_topology(
        &mut self,
        source: NodeId,
        target: NodeId,
        options: MergeTopologyOptions,
    ) -> Result<MergeTopologyReport, StoreError> {
        if !self.remote && self.store.policy.is_read_only() {
            return Err(StoreError::ReadOnly);
        }
        let node = self
            .store
            .node(source)
            .ok_or(StoreError::MissingNode(source))?;
        if !self.store.graph.nodes.contains_key(&target) {
            return Err(StoreError::MissingNode(target));
        }
        if !self.remote && !self.store.policy.node_deletable(&node) {
            return Err(StoreError::NotDeletable(source));
        }
        if self.store.branch_has_ancestor(target, source) {
            return Err(StoreError::BranchCycle {
                node: source,
                parent: target,
            });
        }
        let mut report = MergeTopologyReport::default();
        self.store
            .for_each_branch_child(Some(source), &mut |id| report.promoted_children.push(id));
        let checkpoint = self.ops.len();
        if let Err(error) = self.append_children(target, &report.promoted_children) {
            self.rollback_to(checkpoint);
            return Err(error);
        }
        if options.preserve_source_ports {
            self.transfer_ports(source, target, &mut report);
        }
        let mut incident = Vec::new();
        self.store
            .for_each_node_edge(source, &mut |id| incident.push(id));
        let endpoint = |owner, anchor: EdgeAnchor| {
            if owner != source {
                (owner, anchor)
            } else if !options.preserve_source_ports && anchor.port_id().is_some() {
                (target, EdgeAnchor::default())
            } else {
                (target, anchor)
            }
        };
        for id in incident {
            let edge = &self.store.graph.edges[&id];
            let (new_source, new_source_anchor) = endpoint(edge.source, edge.source_anchor);
            let (new_target, new_target_anchor) = endpoint(edge.target, edge.target_anchor);
            if edge.kind == EdgeKind::Structural
                || (new_source == new_target
                    && options.self_loop_policy == MergeSelfLoopPolicy::Remove)
            {
                // Leave these incident to the source for the final deletion.
                continue;
            }
            let op = UndoOp::Reconnect {
                edge: id,
                old_source: edge.source,
                old_source_anchor: edge.source_anchor,
                old_target: edge.target,
                old_target_anchor: edge.target_anchor,
                new_source,
                new_source_anchor,
                new_target,
                new_target_anchor,
                removed: Vec::new(),
            };
            self.store.apply_redo_op(&op);
            self.ops.push(op);
            report.retargeted_edges.push(id);
        }
        report.removed_edges = self.delete([source], []).removed_edges;
        // A contraction can close a longer path even when no self-loop survives.
        // Validate the final adjacency, excluding edges removed by this merge.
        let policy = &self.store.policy;
        if !self.remote
            && !policy.allow_cycles
            && report.retargeted_edges.iter().any(|&id| {
                let edge = &self.store.graph.edges[&id];
                crate::policy::edge_participates_in_cycle_check(edge.kind, policy)
                    && crate::policy::creates_cycle(
                        self.store,
                        policy,
                        edge.source,
                        edge.target,
                        Some(id),
                        &Default::default(),
                    )
            })
        {
            self.rollback_to(checkpoint);
            return Err(StoreError::ConnectionRejected(
                ConnectionRejection::CycleDetected,
            ));
        }
        Ok(report)
    }

    fn append_children(&mut self, target: NodeId, children: &[NodeId]) -> Result<(), StoreError> {
        if children.is_empty() {
            return Ok(());
        }
        let mut existing = Vec::new();
        self.store.for_each_branch_child(Some(target), &mut |id| {
            existing.push(id);
        });
        let mut last = existing
            .last()
            .map_or(-1, |id| self.store.graph.nodes[id].sibling_order);
        if last.checked_add(children.len() as i64).is_none() {
            // Only renumber existing siblings if the order space is exhausted.
            last = (existing.len() as i64 - 1) * 10;
            self.reorder_siblings(Some(target), existing)?;
        }
        for &child in children {
            last += 1;
            self.reparent_branch(child, Some(target), last, None)?;
        }
        Ok(())
    }

    fn transfer_ports(&mut self, source: NodeId, target: NodeId, report: &mut MergeTopologyReport) {
        let mut keys = std::collections::BTreeSet::new();
        self.store.for_each_node_port(target, &mut |p| {
            keys.insert(p.key.into_owned());
        });
        // Reserve every original name before generating suffixes for collisions.
        let mut collisions = std::collections::BTreeSet::new();
        self.store.for_each_node_port(source, &mut |p| {
            if !keys.insert(p.key.into_owned()) {
                collisions.insert(p.id);
            }
            report.transferred_ports.push(p.id);
        });
        for &port in &report.transferred_ports {
            let old_key = self.store.graph.ports[&port].key.clone();
            let mut new_key = old_key.clone();
            if collisions.contains(&port) {
                let mut suffix = 2;
                loop {
                    new_key = format!("{old_key}_{suffix}");
                    if keys.insert(new_key.clone()) {
                        break;
                    }
                    suffix += 1;
                }
            }
            let op = UndoOp::TransferPort {
                port,
                source,
                target,
                old_key,
                new_key,
            };
            self.store.apply_redo_op(&op);
            self.ops.push(op);
        }
    }
}
