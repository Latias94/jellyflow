use crate::{MindmapError, MindmapPolicy};
use jellyflow::{
    BranchLayoutMode as Mode, BranchSide as Side, GraphSource, NodeFacts, NodeId, StoreError,
};
use rustc_hash::{FxHashMap, FxHashSet};

pub(crate) fn facts(source: &dyn GraphSource, id: NodeId) -> Result<NodeFacts<'_>, MindmapError> {
    source.node(id).ok_or(StoreError::MissingNode(id).into())
}

pub(crate) fn children(source: &dyn GraphSource, parent: Option<NodeId>) -> Vec<NodeId> {
    let mut ids = Vec::new();
    source.for_each_branch_child(parent, &mut |id| ids.push(id));
    ids
}

pub(crate) fn ancestry(source: &dyn GraphSource, id: NodeId) -> Result<Vec<NodeId>, MindmapError> {
    let mut path = vec![];
    let mut seen = FxHashSet::default();
    let mut next = Some(id);
    while let Some(node) = next {
        if !seen.insert(node) {
            return Err(MindmapError::Invalid("cyclic branch hierarchy"));
        }
        path.push(node);
        next = facts(source, node)?.branch_parent;
    }
    Ok(path)
}
pub(crate) fn root(source: &dyn GraphSource, id: NodeId) -> Result<NodeId, MindmapError> {
    Ok(*ancestry(source, id)?.last().unwrap())
}

/// The bilateral section starts at a document root or a change of layout mode.
/// Descendants inherit the section's first-level wing, even if their own side is Auto.
pub(crate) fn orientation(
    source: &dyn GraphSource,
    policy: &MindmapPolicy,
    id: NodeId,
) -> Result<(Mode, Option<Side>), MindmapError> {
    let mut mode = policy.default_layout;
    let mut wing = None;
    let mut parent_x = None;
    for node in ancestry(source, id)?.into_iter().rev() {
        let n = facts(source, node)?;
        let next = n.branch_layout.unwrap_or(mode);
        if next != mode {
            wing = None;
        } else if mode == Mode::Bilateral
            && wing.is_none()
            && let Some(x) = parent_x
        {
            wing = Some(match n.branch_side {
                Side::Auto if n.pos.x < x => Side::Left,
                Side::Auto => Side::Right,
                side => side,
            });
        }
        mode = next;
        parent_x = Some(n.pos.x);
    }
    Ok((mode, wing))
}
pub(crate) fn splits(
    source: &dyn GraphSource,
    policy: &MindmapPolicy,
    parent: Option<NodeId>,
) -> bool {
    parent.is_some_and(|p| matches!(orientation(source, policy, p), Ok((Mode::Bilateral, None))))
}
pub(crate) fn side_of(source: &dyn GraphSource, id: NodeId) -> Option<Side> {
    let n = source.node(id)?;
    Some(match n.branch_side {
        Side::Auto if n.pos.x < source.node(n.branch_parent?)?.pos.x => Side::Left,
        Side::Auto => Side::Right,
        side => side,
    })
}

/// Index in the complete child list, including hidden and opposite-wing records.
/// The previous visible neighbor is before_vis and the next is after_vis.
/// Prefer the next neighbor when both exist. A missing pair appends to the wing.
pub fn document_slot(
    source: &dyn GraphSource,
    parent: Option<NodeId>,
    visible_wing: Option<Side>,
    before_vis: Option<NodeId>,
    after_vis: Option<NodeId>,
) -> usize {
    slot(
        source,
        &children(source, parent),
        visible_wing,
        before_vis,
        after_vis,
    )
}
pub(crate) fn slot(
    source: &dyn GraphSource,
    ids: &[NodeId],
    wing: Option<Side>,
    before: Option<NodeId>,
    after: Option<NodeId>,
) -> usize {
    let wing = wing.filter(|s| *s != Side::Auto);
    let visible = |id: NodeId| {
        source.node(id).is_some_and(|n| !n.hidden)
            && wing.is_none_or(|s| side_of(source, id) == Some(s))
    };
    let index = |id| ids.iter().position(|&n| n == id && visible(id));
    after
        .and_then(index)
        .or_else(|| before.and_then(index).map(|i| i + 1))
        .or_else(|| wing.and_then(|_| ids.iter().rposition(|&n| visible(n)).map(|i| i + 1)))
        .unwrap_or(ids.len())
}

pub(crate) fn selected_roots(
    source: &dyn GraphSource,
    nodes: &[NodeId],
) -> Result<Vec<NodeId>, MindmapError> {
    let set: FxHashSet<_> = nodes.iter().copied().collect();
    let mut ordered = vec![];
    for &id in &set {
        if !ancestry(source, id)?[1..].iter().any(|n| set.contains(n)) {
            let n = facts(source, id)?;
            ordered.push((n.branch_parent, n.sibling_order, id));
        }
    }
    ordered.sort_unstable();
    Ok(ordered.into_iter().map(|(_, _, id)| id).collect())
}
pub(crate) fn descendants(source: &dyn GraphSource, roots: &[NodeId]) -> Vec<NodeId> {
    // The default GraphSource child visitor scans every node on each call.
    let indexed = source.index_capabilities().branch_children;
    let mut by_parent = FxHashMap::<_, Vec<_>>::default();
    if !indexed {
        source.for_each_node(&mut |n| {
            if let Some(parent) = n.branch_parent {
                by_parent.entry(parent).or_default().push(n.id);
            }
        });
    }
    let mut ids = Vec::new();
    let mut seen = FxHashSet::default();
    let mut stack = roots.to_vec();
    while let Some(id) = stack.pop() {
        if seen.insert(id) {
            ids.push(id);
            if indexed {
                source.for_each_branch_child(Some(id), &mut |child| stack.push(child));
            } else if let Some(children) = by_parent.remove(&id) {
                stack.extend(children);
            }
        }
    }
    ids
}
