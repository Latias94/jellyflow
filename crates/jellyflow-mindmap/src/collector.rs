use crate::{
    MindmapCommand, MindmapPolicy, PendingNodeSpec, SiblingPosition,
    ordering::{BranchIndex, Measurements, children, slot},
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
    pub fn resolve<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        policy: &MindmapPolicy,
    ) -> Option<CollectorSlot> {
        let parent = if source.node(self.parent).is_some() {
            self.parent
        } else {
            self.fallback_root.filter(|&id| {
                source
                    .node(id)
                    .is_some_and(|n| n.hierarchy_parent().is_none())
            })?
        };
        let mut index = BranchIndex::new(source, policy, Measurements::Authored);
        let split = index.splits(Some(parent));
        let side = self.side.filter(|s| split && *s != BranchSide::Auto);
        let after = self.after_sibling.filter(|&id| {
            source
                .node(id)
                .is_some_and(|n| !n.hidden && n.branch_parent == Some(parent))
                && side.is_none_or(|s| index.side_of(id) == Some(s))
        });
        let wing = side.or_else(|| after.filter(|_| split).and_then(|id| index.side_of(id)));
        let index = slot(
            &mut index,
            &children(source, Some(parent)),
            wing,
            after,
            None,
        );
        Some(CollectorSlot {
            parent,
            after_sibling: after,
            side: wing,
            index,
        })
    }
    pub fn next_command<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        policy: &MindmapPolicy,
        new_node: PendingNodeSpec,
    ) -> Option<MindmapCommand> {
        let slot = self.resolve(source, policy)?;
        // The slot includes the inferred wing for positioning. Only a host
        // choice should be passed to the planner as a persistent side lock.
        let side = slot.side.filter(|&wing| self.side == Some(wing));
        Some(if let Some(anchor) = slot.after_sibling {
            MindmapCommand::InsertSibling {
                anchor,
                position: SiblingPosition::After,
                new_node,
                side,
            }
        } else {
            MindmapCommand::InsertChild {
                parent: slot.parent,
                new_node,
                side,
            }
        })
    }
}
