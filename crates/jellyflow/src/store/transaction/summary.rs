use crate::ids::NodeId;
use crate::model::BranchSummary;
use crate::store::history::UndoOp;
use crate::store::{GraphSource, GraphTransaction, StoreError};

impl<N: Clone, E: Clone, P: Clone> GraphTransaction<'_, N, E, P> {
    pub(super) fn validate_summaries(&mut self) -> Result<(), StoreError> {
        let mut parents: Vec<_> = self.touched_summary_parents.drain().collect();
        parents.sort_unstable();
        let mut repairs = Vec::new();
        for parent in parents {
            let Some(owners) = self.store.index.summary_children_by_parent.get(&parent) else {
                continue;
            };
            // GraphIndex keeps owners in NodeId order.
            for &owner in owners {
                let summary = self.store.graph.nodes[&owner]
                    .branch_summary
                    .as_ref()
                    .unwrap();
                if !summary.valid_range(owner, self.store) {
                    let after = self.repair_invalid_range(owner, summary)?;
                    repairs.push((owner, after));
                }
            }
        }
        for (owner, after) in repairs {
            self.replace_summary(owner, after, false);
        }
        Ok(())
    }

    // Preserve the single-member move and infallible delete contracts. A
    // separate insertion, reorder or explicit range edit must validate as given.
    fn repair_invalid_range(
        &self,
        owner: NodeId,
        summary: &BranchSummary,
    ) -> Result<Option<BranchSummary>, StoreError> {
        let parent = Some(summary.parent);
        let mut moved = None;
        let mut deleted = false;
        let invalid = StoreError::InvalidSummary(owner);
        for op in &self.ops {
            match op {
                UndoOp::ReparentBranch {
                    node,
                    old_parent,
                    new_parent,
                    ..
                } if *new_parent == parent => {
                    if *old_parent != parent
                        || !summary.targets.contains(node)
                        || moved.is_some_and(|id| id != *node)
                    {
                        return Err(invalid);
                    }
                    moved = Some(*node);
                }
                UndoOp::ReorderSiblings { parent: p, .. } if *p == parent => return Err(invalid),
                UndoOp::AddSubgraph { nodes, .. }
                    if nodes
                        .iter()
                        .any(|n| n.id == owner || n.branch_parent == parent) =>
                {
                    return Err(invalid);
                }
                UndoOp::SetBranchSummary {
                    node,
                    pruned_by_delete,
                    ..
                } if *node == owner => {
                    if !pruned_by_delete {
                        return Err(invalid);
                    }
                    deleted = true;
                }
                UndoOp::Delete {
                    reparented_branches,
                    ..
                } => {
                    deleted |= reparented_branches.iter().any(|r| r.2 == parent);
                }
                _ => {}
            }
        }
        if let Some(id) = moved {
            let mut after = summary.clone();
            after.targets.retain(|&target| target != id);
            if after.valid_range(owner, self.store) {
                return Ok(Some(after));
            }
        } else if deleted {
            return Ok(None);
        }
        Err(invalid)
    }

    fn replace_summary(
        &mut self,
        node: NodeId,
        after: Option<BranchSummary>,
        pruned_by_delete: bool,
    ) {
        let before = self.store.graph.nodes[&node].branch_summary.clone();
        self.touched_summary_parents
            .extend(before.iter().chain(&after).map(|s| s.parent));
        let op = UndoOp::SetBranchSummary {
            node,
            before,
            after,
            pruned_by_delete,
        };
        self.store.apply_redo_op(&op);
        self.ops.push(op);
    }

    // Ranges may be temporarily incomplete. Reconcile once per owner against
    // the final parents so the undo log never retains intermediate target lists.
    pub(super) fn prune_reparented(&mut self, checkpoint: usize) {
        let owners: Vec<_> = self.summary_edits.keys().copied().collect();
        for owner in owners {
            self.prune_owner(owner, checkpoint);
        }
    }

    pub(super) fn prune_owner(&mut self, owner: NodeId, checkpoint: usize) {
        let nodes = &self.store.graph.nodes;
        let Some(range) = nodes.get(&owner).and_then(|n| n.branch_summary.as_ref()) else {
            return;
        };
        let mut detached = rustc_hash::FxHashSet::default();
        for &index in self.summary_edits[&owner].iter().rev() {
            if index < checkpoint {
                break;
            }
            // An explicit assignment supersedes every earlier membership, even
            // when the new target list contains the same detached node.
            let UndoOp::ReparentBranch { node, .. } = &self.ops[index] else {
                break;
            };
            if nodes
                .get(node)
                .is_some_and(|n| n.branch_parent != Some(range.parent))
            {
                detached.insert(*node);
            }
        }
        if detached.is_empty() {
            return;
        }
        let mut after = range.clone();
        after.targets.retain(|id| !detached.contains(id));
        if range != &after {
            self.replace_summary(owner, (!after.targets.is_empty()).then_some(after), false);
        }
    }

    pub(super) fn prune_deleted(&mut self, detached: &[NodeId]) {
        let removed: rustc_hash::FxHashSet<_> = detached.iter().copied().collect();
        let mut owners = std::collections::BTreeSet::new();
        for &node in detached {
            self.store.for_each_summary_for_target(node, &mut |id| {
                owners.insert(id);
            });
            self.store.for_each_branch_summary_child(node, &mut |id| {
                owners.insert(id);
            });
        }
        for owner in owners {
            let mut after = self.store.graph.nodes[&owner]
                .branch_summary
                .clone()
                .unwrap();
            after.targets.retain(|id| !removed.contains(id));
            let attached =
                !after.targets.is_empty() && self.store.graph.nodes.contains_key(&after.parent);
            self.replace_summary(owner, attached.then_some(after), true);
        }
    }

    pub fn set_branch_summary(
        &mut self,
        node: NodeId,
        summary: Option<BranchSummary>,
    ) -> Result<bool, StoreError> {
        let record = self
            .store
            .graph
            .nodes
            .get(&node)
            .ok_or(StoreError::MissingNode(node))?;
        if let Some(range) = &summary {
            self.store
                .validate_summary_parent(node, record.branch_parent, range)?;
        }
        let changed = record.branch_summary != summary;
        if let Some(edits) = self.summary_edits.get_mut(&node) {
            edits.push(self.ops.len());
        } else if !changed {
            return Ok(false);
        }
        self.replace_summary(node, summary, false);
        Ok(changed)
    }
}
