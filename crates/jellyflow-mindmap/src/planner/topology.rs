use super::{Change, Editor, Error, Result, Slot, attached_summary, finite};
use crate::{
    PendingNodePlacement, PendingNodeSpec, SiblingDirection, SiblingPosition, ordering::*,
};
use jellyflow::{BranchSide as Side, BranchSummary, CanvasPoint, GraphSource, NodeId};
use rustc_hash::{FxHashMap, FxHashSet};

impl Editor<'_, '_> {
    pub(super) fn touch(&mut self, id: NodeId) -> Result<()> {
        self.plan.affected_roots.push(self.branches.get(id)?.root);
        Ok(())
    }
    pub(super) fn set_side(&mut self, node: NodeId, side: Side, locked: bool) -> Result<()> {
        let n = facts(&self.draft, node)?;
        if n.branch_side != side {
            let (parent, sibling_order) = (n.branch_parent, n.sibling_order);
            self.draft.reparent(node, parent, sibling_order, side)?;
            self.plan.changes.push(Change::ReparentBranch {
                node,
                parent,
                sibling_order,
                side: Some(side),
            });
        }
        let n = self.draft.edit(node)?;
        if n.branch_side_locked != locked {
            n.branch_side_locked = locked;
            self.plan
                .changes
                .push(Change::SetBranchSideLocked { node, locked });
        }
        Ok(())
    }
    pub(super) fn offset(&mut self, node: NodeId, offset: CanvasPoint) -> Result<()> {
        let n = self.draft.edit(node)?;
        finite(offset)?;
        if n.branch_offset != offset {
            n.branch_offset = offset;
            self.plan
                .changes
                .push(Change::SetBranchOffset { node, offset });
        }
        Ok(())
    }
    pub(super) fn clear_offsets(&mut self, roots: &[NodeId]) -> Result<()> {
        for node in descendants(&self.draft, roots) {
            self.offset(node, CanvasPoint::default())?;
        }
        Ok(())
    }
    pub(super) fn reorder(&mut self, parent: Option<NodeId>, ids: Vec<NodeId>) -> Result<()> {
        let mut changed = false;
        for (i, &id) in ids.iter().enumerate() {
            if facts(&self.draft, id)?.sibling_order != i as i64 * 10 {
                self.draft.edit(id)?.sibling_order = i as i64 * 10;
                changed = true;
            }
        }
        if changed {
            self.plan.changes.push(Change::ReorderSiblings {
                parent,
                ordered_nodes: ids.clone(),
            });
        }
        self.draft.set_children(parent, ids);
        Ok(())
    }
    pub(super) fn insert(
        &mut self,
        spec: &PendingNodeSpec,
        parent: NodeId,
        side: Option<Side>,
        at: Slot,
    ) -> Result<()> {
        let pos = facts(&self.draft, parent)?.pos;
        if let Slot::Between(before, after) = at
            && self.branches.splits(Some(parent))
            && let Some(anchor) = before.or(after)
            && facts(&self.draft, anchor)?.branch_side == Side::Auto
            && let Some(wing) = self.branches.side_of(anchor)
        {
            self.set_side(anchor, wing, false)?;
        }
        self.draft.add(spec, pos)?;
        self.attach(&[spec.id], Some(parent), side, at)?;
        self.enroll_sibling(parent, spec.id)?;
        self.record_creation(spec.clone())
    }
    pub(super) fn record_creation(&mut self, spec: PendingNodeSpec) -> Result<()> {
        let id = spec.id;
        let n = facts(&self.draft, id)?;
        self.plan.create_nodes.push(PendingNodePlacement {
            spec,
            pos: n.pos,
            branch_parent: n.branch_parent,
            sibling_order: n.sibling_order,
            branch_side: n.branch_side,
            branch_side_locked: n.branch_side_locked,
            branch_connector: n.branch_connector,
            branch_summary: n.branch_summary.cloned(),
        });
        self.plan.next_selection = Some(vec![id]);
        self.plan.edit_target = Some(id);
        Ok(())
    }
    pub(super) fn set_summary(
        &mut self,
        node: NodeId,
        summary: Option<BranchSummary>,
    ) -> Result<()> {
        self.draft.set_summary(node, summary.clone())?;
        self.plan
            .changes
            .push(Change::SetBranchSummary { node, summary });
        Ok(())
    }
    pub(super) fn enroll_sibling(&mut self, parent: NodeId, node: NodeId) -> Result<()> {
        // Insertion normalizes orders across both wings, including hidden siblings.
        let inserted = facts(&self.draft, node)?;
        let (order, side) = (inserted.sibling_order, inserted.branch_side);
        let mut owners = Vec::new();
        self.draft
            .for_each_branch_summary_child(parent, &mut |id| owners.push(id));
        for owner in owners {
            let mut range = attached_summary(&self.draft, owner)?.clone();
            let mut targets = Vec::with_capacity(range.targets.len() + 1);
            let mut wing = Side::Auto;
            for &id in &range.targets {
                let n = facts(&self.draft, id)?;
                if n.branch_side != Side::Auto {
                    wing = n.branch_side;
                }
                targets.push((n.sibling_order, id));
            }
            // Unpersisted ranges still occupy a visible wing. A sibling on
            // the opposite wing can share their document interval.
            if wing == Side::Auto
                && self.branches.splits(Some(parent))
                && let Some(&target) = range.targets.first()
            {
                wing = self.branches.side_of(target).unwrap_or(Side::Auto);
                if side != Side::Auto && wing != side && !range.valid_range(owner, &self.draft) {
                    self.set_side(target, wing, false)?;
                }
            }
            if (wing == Side::Auto || side == Side::Auto || wing == side)
                && targets.iter().any(|&(key, _)| key < order)
                && targets.iter().any(|&(key, _)| key > order)
            {
                targets.push((order, node));
                targets.sort_unstable();
                range.targets = targets.into_iter().map(|(_, id)| id).collect();
                self.set_summary(owner, Some(range))?;
            }
        }
        Ok(())
    }
    pub(super) fn reparent(
        &mut self,
        node: NodeId,
        parent: Option<NodeId>,
        sibling_order: i64,
        side: Side,
        locked: bool,
    ) -> Result<()> {
        self.draft.reparent(node, parent, sibling_order, side)?;
        self.plan.changes.push(Change::ReparentBranch {
            node,
            parent,
            sibling_order,
            side: Some(side),
        });
        self.set_side(node, side, locked)?;
        self.offset(node, CanvasPoint::default())?;
        if parent.is_none() {
            self.plan.affected_roots.push(node);
        }
        Ok(())
    }
    pub(super) fn attach(
        &mut self,
        ids: &[NodeId],
        parent: Option<NodeId>,
        side: Option<Side>,
        at: Slot,
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let moving: FxHashSet<_> = ids.iter().copied().collect();
        if let Some(p) = parent {
            self.touch(p)?;
        }
        let (before, after) = match at {
            Slot::Between(before, after) => (before, after),
            _ => (None, None),
        };
        let split = self.branches.splits(parent);
        let explicit = side.filter(|s| *s != Side::Auto);
        let wing = if split {
            explicit.or_else(|| before.or(after).and_then(|id| self.branches.side_of(id)))
        } else {
            None
        };
        let mut list = children(&self.draft, parent);
        list.retain(|id| !moving.contains(id));
        let index = match at {
            Slot::First => 0,
            Slot::AutoSibling(anchor, position) => {
                list.iter()
                    .position(|&id| id == anchor)
                    .ok_or(Error::Invalid("missing sibling slot"))?
                    + usize::from(position == SiblingPosition::After)
            }
            _ => slot(&mut self.branches, &list, wing, before, after),
        };
        // Cross-parent moves stage outside the destination before normalization.
        let mut provisional = list
            .last()
            .and_then(|&id| self.draft.node(id))
            .map_or(0, |n| n.sibling_order);
        if provisional.checked_add(ids.len() as i64).is_none() {
            self.reorder(parent, list.clone())?;
            provisional = list.len() as i64 * 10;
        }
        self.draft.prune_detached(ids, parent);
        for &node in ids {
            let n = facts(&self.draft, node)?;
            let same = n.branch_parent == parent;
            let target = if parent.is_none() {
                Side::Auto
            } else {
                wing.or(explicit)
                    .unwrap_or(if same { n.branch_side } else { Side::Auto })
            };
            let locked = parent.is_some()
                && ((same && n.branch_side_locked)
                    || (split && explicit.is_some() && (!same || n.branch_side != target)));
            if !same && n.branch_parent.is_some() {
                self.touch(node)?;
            }
            if same {
                self.set_side(node, target, locked)?;
                self.offset(node, CanvasPoint::default())?;
            } else {
                provisional += 1;
                self.reparent(node, parent, provisional, target, locked)?;
            }
        }
        list.splice(index..index, ids.iter().copied());
        self.reorder(parent, list)
    }
    fn visible(&self, id: NodeId) -> bool {
        self.draft.node(id).is_some_and(|n| !n.hidden)
            && self
                .geometry
                .visible_nodes
                .as_ref()
                .is_none_or(|v| v.contains(&id))
    }
    pub(super) fn swap(&mut self, node: NodeId, direction: SiblingDirection) -> Result<()> {
        let parent = facts(&self.draft, node)?.branch_parent;
        let split = self.branches.splits(parent);
        let wing = self.branches.side_of(node);
        let mut list = children(&self.draft, parent);
        let peers: Vec<_> = list
            .iter()
            .copied()
            .filter(|&id| self.visible(id) && (!split || self.branches.side_of(id) == wing))
            .collect();
        let Some(i) = peers.iter().position(|&id| id == node) else {
            return Ok(());
        };
        let index = match direction {
            SiblingDirection::Prev => i.wrapping_sub(1),
            SiblingDirection::Next => i + 1,
        };
        if let Some(&other) = peers.get(index) {
            let a = slot(&mut self.branches, &list, None, None, Some(node));
            let b = slot(&mut self.branches, &list, None, None, Some(other));
            list.swap(a, b);
            self.reorder(parent, list)?;
            self.touch(node)?;
        }
        Ok(())
    }
    pub(super) fn change_depth(&mut self, nodes: &[NodeId], indent: bool) -> Result<()> {
        let ids = selected_roots(&self.draft, nodes)?;
        let selected: FxHashSet<_> = ids.iter().copied().collect();
        let mut groups = std::collections::BTreeMap::<NodeId, Vec<NodeId>>::new();
        if indent {
            // Each visible peer list needs only its last unselected predecessor.
            let mut visited = FxHashSet::default();
            for id in ids {
                let parent = facts(&self.draft, id)?.branch_parent;
                if !visited.insert(parent) {
                    continue;
                }
                let split = self.branches.splits(parent);
                let mut previous = FxHashMap::default();
                for peer in children(&self.draft, parent) {
                    if !self.visible(peer) {
                        continue;
                    }
                    let wing = if split {
                        self.branches.side_of(peer)
                    } else {
                        None
                    };
                    if !selected.contains(&peer) {
                        previous.insert(wing, peer);
                    } else if let Some(&anchor) = previous.get(&wing) {
                        groups.entry(anchor).or_default().push(peer);
                    }
                }
            }
        } else {
            for id in ids {
                if let Some(p) = facts(&self.draft, id)?.branch_parent {
                    groups.entry(p).or_default().push(id);
                }
            }
        }
        for (p, ids) in groups {
            if indent {
                self.attach(&ids, Some(p), None, Slot::Append)?;
            } else {
                let grandparent = facts(&self.draft, p)?.branch_parent;
                self.attach(&ids, grandparent, None, Slot::Between(Some(p), None))?;
            }
        }
        Ok(())
    }
}
