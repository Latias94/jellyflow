use crate::{
    MindmapCommand, MindmapPolicy, PendingNodeSpec, SiblingPosition, document_slot,
    ordering::{side_of, splits},
};
use jellyflow::{BranchSide, GraphSource, NodeId};

/// Stable topic and insertion cursor for a series of excerpts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CollectorTarget {
    pub parent: NodeId,
    pub after_sibling: Option<NodeId>,
    pub side: Option<BranchSide>,
    pub fallback_root: Option<NodeId>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CollectorSlot {
    pub parent: NodeId,
    pub after_sibling: Option<NodeId>,
    pub side: Option<BranchSide>,
    pub index: usize,
}
impl CollectorTarget {
    pub fn new(parent: NodeId) -> Self {
        Self {
            parent,
            after_sibling: None,
            side: None,
            fallback_root: None,
        }
    }
    /// None directs the host to its free inbox. A stale cursor never becomes a new parent.
    pub fn resolve(
        &self,
        source: &dyn GraphSource,
        policy: &MindmapPolicy,
    ) -> Option<CollectorSlot> {
        let parent = if source.node(self.parent).is_some() {
            self.parent
        } else {
            self.fallback_root
                .filter(|&id| source.node(id).is_some_and(|n| n.branch_parent.is_none()))?
        };
        let split = splits(source, policy, Some(parent));
        let side = self.side.filter(|s| split && *s != BranchSide::Auto);
        let after = self.after_sibling.filter(|&id| {
            parent == self.parent
                && source
                    .node(id)
                    .is_some_and(|n| !n.hidden && n.branch_parent == Some(parent))
                && side.is_none_or(|s| side_of(source, id) == Some(s))
        });
        let side = side.or_else(|| after.filter(|_| split).and_then(|id| side_of(source, id)));
        let index = document_slot(source, Some(parent), side, after, None);
        Some(CollectorSlot {
            parent,
            after_sibling: after,
            side,
            index,
        })
    }
    pub fn next_command(
        &self,
        source: &dyn GraphSource,
        policy: &MindmapPolicy,
        new_node: PendingNodeSpec,
    ) -> Option<MindmapCommand> {
        let slot = self.resolve(source, policy)?;
        Some(if let Some(anchor) = slot.after_sibling {
            MindmapCommand::InsertSibling {
                anchor,
                position: SiblingPosition::After,
                new_node,
                side: slot.side,
            }
        } else {
            MindmapCommand::InsertChild {
                parent: slot.parent,
                new_node,
                side: slot.side,
            }
        })
    }
}
