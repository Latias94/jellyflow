use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::ids::NodeId;

use super::BranchSide;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SummaryBracketShape {
    #[default]
    CurlyBrace,
    SquareBracket,
    StraightBar,
}

/// A sibling range owned by a separate summary subtree.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BranchSummary {
    pub parent: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<SummaryBracketShape>,
    pub targets: Vec<NodeId>,
}

impl BranchSummary {
    pub fn new(parent: NodeId, targets: impl IntoIterator<Item = NodeId>) -> Self {
        let mut seen = BTreeSet::new();
        Self {
            parent,
            shape: None,
            targets: targets.into_iter().filter(|id| seen.insert(*id)).collect(),
        }
    }

    #[must_use]
    pub fn with_shape(mut self, shape: impl Into<Option<SummaryBracketShape>>) -> Self {
        self.shape = shape.into();
        self
    }
    /// Checks target membership, wing compatibility and sibling contiguity.
    pub fn valid_range(&self, owner: NodeId, source: &dyn crate::GraphSource) -> bool {
        if self.parent == owner || self.targets.is_empty() || source.node(self.parent).is_none() {
            return false;
        }
        let mut ids = BTreeSet::new();
        let mut orders = BTreeSet::new();
        let mut wing = BranchSide::Auto;
        for &id in &self.targets {
            let Some(target) = source.node(id) else {
                return false;
            };
            if id == owner || target.branch_parent != Some(self.parent) || !ids.insert(id) {
                return false;
            }
            if target.branch_side != BranchSide::Auto {
                if wing != BranchSide::Auto && wing != target.branch_side {
                    return false;
                }
                wing = target.branch_side;
            }
            orders.insert((target.sibling_order, id));
        }
        if ids.len() == 1 {
            return true;
        }
        let mut gap = false;
        source.for_each_branch_child(Some(self.parent), &mut |id| {
            if !ids.contains(&id)
                && let Some(sibling) = source.node(id)
            {
                let key = (sibling.sibling_order, id);
                gap |= (wing == BranchSide::Auto
                    || sibling.branch_side == wing
                    || sibling.branch_side == BranchSide::Auto)
                    && orders.first() < Some(&key)
                    && Some(&key) < orders.last();
            }
        });
        !gap
    }
}
