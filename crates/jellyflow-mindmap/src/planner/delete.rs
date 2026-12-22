use super::{Change, Editor, Result};
use crate::{
    BranchDeleteMode,
    ordering::{branch_subtree, children, facts},
};
use jellyflow::{BranchSide as Side, GraphSource, NodeId, StoreError};
use rustc_hash::FxHashSet;

impl<S: GraphSource + ?Sized> Editor<'_, '_, S> {
    fn promote(
        &mut self,
        parent: Option<NodeId>,
        deleted: &FxHashSet<NodeId>,
    ) -> Result<Vec<NodeId>> {
        // Flatten deleted slots in document order, stopping at each first survivor.
        let mut stack = Vec::new();
        let mut list = Vec::new();
        let split = self.branches.splits(parent);
        for child in children(&self.draft, parent) {
            if !deleted.contains(&child) {
                list.push(child);
                continue;
            }
            let n = facts(&self.draft, child)?;
            let (side, locked) = if parent.is_none() {
                (Side::Auto, false)
            } else if n.branch_side != Side::Auto {
                (n.branch_side, n.branch_side_locked)
            } else if split {
                (self.branches.side_of(child).unwrap_or(Side::Auto), false)
            } else {
                (Side::Auto, false)
            };
            stack.push(child);
            while let Some(node) = stack.pop() {
                if deleted.contains(&node) {
                    stack.extend(children(&self.draft, Some(node)).into_iter().rev());
                    continue;
                }
                let sibling_order = list.len() as i64 * 10;
                self.reparent(node, parent, sibling_order, side, locked)?;
                list.push(node);
            }
        }
        Ok(list)
    }

    pub(super) fn delete(
        &mut self,
        source: &S,
        nodes: &[NodeId],
        mode: BranchDeleteMode,
    ) -> Result<()> {
        let mut removed = Vec::new();
        let mut deleted = FxHashSet::default();
        for &id in nodes {
            self.touch(id)?;
        }
        let candidates = match mode {
            BranchDeleteMode::DeleteSubtree => branch_subtree(&self.draft, nodes),
            BranchDeleteMode::PromoteChildren => nodes.to_vec(),
        };
        for id in candidates {
            if deleted.insert(id) {
                if !source.policy().node_deletable(&facts(source, id)?) {
                    return Err(StoreError::NotDeletable(id).into());
                }
                removed.push(id);
            }
        }
        if mode == BranchDeleteMode::PromoteChildren {
            let mut visited = FxHashSet::default();
            for &id in &removed {
                let n = facts(source, id)?;
                if n.branch_summary.is_some() {
                    continue;
                }
                let parent = n.branch_parent;
                if parent.is_none_or(|p| !deleted.contains(&p)) && visited.insert(parent) {
                    let order = self.promote(parent, &deleted)?;
                    self.reorder(parent, order)?;
                }
            }
        }
        let detached = self.draft.remove(deleted)?;
        self.plan.changes.push(Change::Delete {
            nodes: removed,
            edges: vec![],
        });
        // Reordering makes the transaction require an explicit repair.
        for node in detached {
            self.plan.changes.push(Change::SetBranchSummary {
                node,
                summary: None,
            });
        }
        self.plan.next_selection = Some(vec![]);
        Ok(())
    }
}
