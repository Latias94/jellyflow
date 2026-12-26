use crate::{MindmapError, MindmapPolicy, PendingNodeSpec};
use jellyflow::{
    BranchAxis, BranchLayoutMode as Mode, BranchSide as Side, CanvasView, GraphSource, NodeFacts,
    NodeId, StoreError, node_bounds_checked,
};
use jellyflow_layout::LayoutGeometry;
use rustc_hash::{FxHashMap, FxHashSet};

pub(crate) fn facts<S: GraphSource + ?Sized>(
    source: &S,
    id: NodeId,
) -> Result<NodeFacts<'_>, MindmapError> {
    source.node(id).ok_or(StoreError::MissingNode(id).into())
}

pub(crate) fn children<S: GraphSource + ?Sized>(source: &S, parent: Option<NodeId>) -> Vec<NodeId> {
    let mut ids = Vec::new();
    source.for_each_branch_child(parent, &mut |id| ids.push(id));
    ids
}

pub(crate) fn ancestry<S: GraphSource + ?Sized>(
    source: &S,
    id: NodeId,
) -> Result<Vec<NodeId>, MindmapError> {
    let mut path = vec![];
    let mut seen = FxHashSet::default();
    let mut next = Some(id);
    while let Some(node) = next {
        if !seen.insert(node) {
            return Err(MindmapError::Invalid("cyclic branch hierarchy"));
        }
        path.push(node);
        next = facts(source, node)?.hierarchy_parent();
    }
    Ok(path)
}
pub(crate) fn root<S: GraphSource + ?Sized>(
    source: &S,
    id: NodeId,
) -> Result<NodeId, MindmapError> {
    Ok(*ancestry(source, id)?.last().unwrap())
}

#[derive(Clone, Copy)]
pub(crate) struct Branch {
    pub root: NodeId,
    pub mode: Mode,
    pub wing: Option<Side>,
}

impl Branch {
    pub fn splits(self) -> bool {
        self.mode == Mode::Bilateral && self.wing.is_none()
    }
}

pub(crate) enum Measurements<'a> {
    Authored,
    Layout(&'a LayoutGeometry),
    View(&'a CanvasView),
}

/// Resolve the original hierarchy once per command, before any reparenting.
pub(crate) struct BranchIndex<'a, S: ?Sized = dyn GraphSource + 'a> {
    source: &'a S,
    policy: &'a MindmapPolicy,
    measurements: Measurements<'a>,
    branches: FxHashMap<NodeId, Branch>,
    summary_wings: FxHashMap<NodeId, Option<Side>>,
    owners_by_target: Option<FxHashMap<NodeId, Vec<NodeId>>>,
}

impl<'a, S: GraphSource + ?Sized> BranchIndex<'a, S> {
    pub fn new(source: &'a S, policy: &'a MindmapPolicy, measurements: Measurements<'a>) -> Self {
        Self {
            source,
            policy,
            measurements,
            branches: FxHashMap::default(),
            summary_wings: FxHashMap::default(),
            owners_by_target: None,
        }
    }

    fn center_x(&self, n: &NodeFacts<'_>) -> Option<f32> {
        let measured = match self.measurements {
            Measurements::View(view) => {
                return Some(view.node_rect(self.source, n.id)?.center()?.x);
            }
            Measurements::Layout(geometry) => geometry.node_sizes.get(&n.id).copied(),
            Measurements::Authored => None,
        };
        let size = n.sizing.resolve(measured, self.policy.default_card_size);
        Some(node_bounds_checked(n.pos, size, n.origin)?.center()?.x)
    }

    fn summary_wing(&mut self, id: NodeId) -> Option<Side> {
        if let Some(&wing) = self.summary_wings.get(&id) {
            return wing;
        }
        if !self.source.index_capabilities().branch_summaries && self.owners_by_target.is_none() {
            let mut owners = FxHashMap::<_, Vec<_>>::default();
            self.source.for_each_node(&mut |n| {
                if let Some(range) = n.branch_summary {
                    for &target in &range.targets {
                        owners.entry(target).or_default().push(n.id);
                    }
                }
            });
            self.owners_by_target = Some(owners);
        }
        // Resolve overlapping ranges together, including hidden members.
        let mut pending = vec![id];
        let mut visited = FxHashSet::default();
        let mut owners = FxHashSet::default();
        let mut wing = None;
        while let Some(target) = pending.pop() {
            if !visited.insert(target) {
                continue;
            }
            let mut visit = |owner| {
                if !owners.insert(owner) {
                    return;
                }
                if let Some(n) = self.source.node(owner)
                    && let Some(range) = n.branch_summary
                {
                    if n.branch_side_locked && n.branch_side != Side::Auto {
                        wing = Some(n.branch_side);
                    }
                    for &member in &range.targets {
                        if let Some(node) = self.source.node(member) {
                            if node.branch_side == Side::Auto {
                                pending.push(member);
                            } else {
                                wing = Some(node.branch_side);
                            }
                        }
                    }
                }
            };
            if let Some(index) = &self.owners_by_target {
                if let Some(ids) = index.get(&target) {
                    ids.iter().copied().for_each(visit);
                }
            } else {
                self.source.for_each_summary_for_target(target, &mut visit);
            }
        }
        self.summary_wings
            .extend(visited.into_iter().map(|member| (member, wing)));
        wing
    }

    pub fn side_of(&mut self, id: NodeId) -> Option<Side> {
        let n = self.source.node(id)?;
        if n.branch_side != Side::Auto {
            return Some(n.branch_side);
        }
        if let Some(wing) = self.summary_wing(id) {
            return Some(wing);
        }
        let parent = self.source.node(n.hierarchy_parent()?)?;
        Some(if self.center_x(&n)? < self.center_x(&parent)? {
            Side::Left
        } else {
            Side::Right
        })
    }

    pub fn get(&mut self, id: NodeId) -> Result<Branch, MindmapError> {
        let mut path = Vec::new();
        let mut seen = FxHashSet::default();
        let mut next = Some(id);
        while let Some(node) = next {
            if self.branches.contains_key(&node) {
                break;
            }
            if !seen.insert(node) {
                return Err(MindmapError::Invalid("cyclic branch hierarchy"));
            }
            let n = facts(self.source, node)?;
            path.push((node, crate::policy::tree_override(n.branch_layout)));
            next = n.hierarchy_parent();
        }
        let mut branch = next.map(|p| self.branches[&p]);
        for (node, layout) in path.into_iter().rev() {
            let mode = if self.policy.layout.is_radial() {
                Mode::Radial
            } else {
                layout.unwrap_or_else(|| {
                    branch.map_or(self.policy.layout.branch_layout_mode(), |parent| {
                        parent.mode
                    })
                })
            };
            let wing = match branch {
                Some(p) if layout.is_none() && p.splits() => self.side_of(node),
                Some(p) if layout.is_none() => p.wing,
                _ => None,
            };
            let info = Branch {
                root: branch.map_or(node, |p| p.root),
                mode,
                wing,
            };
            self.branches.insert(node, info);
            branch = Some(info);
        }
        Ok(self.branches[&id])
    }

    pub fn splits(&mut self, parent: Option<NodeId>) -> bool {
        parent.is_some_and(|p| self.get(p).is_ok_and(Branch::splits))
    }
}

/// Index in the complete child list, including hidden and opposite-wing records.
/// The previous visible neighbor is before_vis and the next is after_vis.
/// Prefer the next neighbor when both exist. A missing pair appends to the wing.
pub fn document_slot<S: GraphSource + ?Sized>(
    source: &S,
    parent: Option<NodeId>,
    visible_wing: Option<Side>,
    before_vis: Option<NodeId>,
    after_vis: Option<NodeId>,
) -> usize {
    slot(
        &mut BranchIndex::new(source, &MindmapPolicy::default(), Measurements::Authored),
        &children(source, parent),
        visible_wing,
        before_vis,
        after_vis,
    )
}
pub(crate) fn slot<S: GraphSource + ?Sized>(
    index: &mut BranchIndex<'_, S>,
    ids: &[NodeId],
    wing: Option<Side>,
    before: Option<NodeId>,
    after: Option<NodeId>,
) -> usize {
    let wing = wing.filter(|s| *s != Side::Auto);
    let mut visible = |id: NodeId| {
        index.source.node(id).is_some_and(|n| !n.hidden)
            && wing.is_none_or(|s| index.side_of(id) == Some(s))
    };
    let mut index = |id| ids.iter().position(|&n| n == id && visible(id));
    after
        .and_then(&mut index)
        .or_else(|| before.and_then(index).map(|i| i + 1))
        .or_else(|| wing.and_then(|_| ids.iter().rposition(|&n| visible(n)).map(|i| i + 1)))
        .unwrap_or(ids.len())
}

pub(crate) fn selected_roots<S: GraphSource + ?Sized>(
    source: &S,
    nodes: &[NodeId],
) -> Result<Vec<NodeId>, MindmapError> {
    let mut ordered = top_level(source, nodes.iter().copied(), |n| {
        Ok((n.branch_parent, n.sibling_order, n.id))
    })?;
    ordered.sort_unstable();
    Ok(ordered.into_iter().map(|(_, _, id)| id).collect())
}

pub(crate) fn wrap_roots<S: GraphSource + ?Sized>(
    source: &S,
    targets: impl IntoIterator<Item = NodeId>,
    parent: &PendingNodeSpec,
    policy: &MindmapPolicy,
    geometry: Option<&LayoutGeometry>,
) -> Result<Vec<NodeId>, MindmapError> {
    if source.node(parent.id).is_some() {
        return Err(StoreError::DuplicateNode(parent.id).into());
    }
    if parent.branch_summary.is_some() {
        return Err(MindmapError::Invalid(
            "a wrapping parent cannot be a summary",
        ));
    }
    let horizontal = policy
        .layout
        .branch_layout_mode()
        .resolve_axes(None)
        .sibling_axis
        == BranchAxis::Horizontal;
    let mut ordered = top_level(source, targets, |n| {
        if n.is_container
            || n.branch_summary.is_some()
            || n.hidden
            || geometry.is_some_and(|g| !g.is_visible(n))
        {
            return Err(MindmapError::Invalid("expected visible, ordinary cards"));
        }
        let measured = geometry.and_then(|g| g.node_sizes.get(&n.id).copied());
        let size = n.sizing.resolve(measured, policy.default_card_size);
        let rect = node_bounds_checked(n.pos, size, n.origin).ok_or(StoreError::InvalidGeometry)?;
        let (x, y) = (rect.left(), rect.top());
        Ok(if horizontal {
            (x, y, n.id)
        } else {
            (y, x, n.id)
        })
    })?;
    if ordered.is_empty() {
        return Err(MindmapError::Invalid("wrapping requires at least one card"));
    }
    ordered.sort_unstable_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then(a.1.total_cmp(&b.1))
            .then(a.2.cmp(&b.2))
    });
    Ok(ordered.into_iter().map(|(_, _, id)| id).collect())
}

fn top_level<S: GraphSource + ?Sized, T>(
    source: &S,
    nodes: impl IntoIterator<Item = NodeId>,
    key: impl Fn(&NodeFacts<'_>) -> Result<T, MindmapError>,
) -> Result<Vec<T>, MindmapError> {
    let set: FxHashSet<_> = nodes.into_iter().collect();
    let mut ordered = vec![];
    let mut covered = FxHashMap::default();
    for &id in &set {
        let n = facts(source, id)?;
        // Validate even cards covered by another selected ancestor.
        let item = key(&n)?;
        let mut next = n.hierarchy_parent();
        let mut path = Vec::new();
        let mut seen = FxHashSet::default();
        let mut selected = false;
        while let Some(parent) = next {
            if !seen.insert(parent) || parent == id {
                return Err(MindmapError::Invalid("cyclic branch hierarchy"));
            }
            if let Some(&known) = covered.get(&parent) {
                selected = known;
                break;
            }
            path.push(parent);
            next = facts(source, parent)?.hierarchy_parent();
        }
        for parent in path.into_iter().rev() {
            selected |= set.contains(&parent);
            covered.insert(parent, selected);
        }
        if !selected {
            ordered.push(item);
        }
    }
    Ok(ordered)
}
pub(crate) fn descendants<S: GraphSource + ?Sized>(source: &S, roots: &[NodeId]) -> Vec<NodeId> {
    walk_descendants(source, roots, true)
}

/// A summary owns a separate subtree that survives deletion of its range's parent.
pub(crate) fn branch_subtree<S: GraphSource + ?Sized>(source: &S, roots: &[NodeId]) -> Vec<NodeId> {
    walk_descendants(source, roots, false)
}

fn walk_descendants<S: GraphSource + ?Sized>(
    source: &S,
    roots: &[NodeId],
    summaries: bool,
) -> Vec<NodeId> {
    // The default GraphSource child visitor scans every node on each call.
    let caps = source.index_capabilities();
    let indexed = caps.branch_children && (!summaries || caps.branch_summaries);
    let mut by_parent = FxHashMap::<_, Vec<_>>::default();
    if !indexed {
        source.for_each_node(&mut |n| {
            let parent = if summaries {
                n.hierarchy_parent()
            } else {
                n.branch_parent
            };
            if let Some(parent) = parent {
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
                if summaries {
                    source.for_each_branch_summary_child(id, &mut |child| stack.push(child));
                }
            } else if let Some(children) = by_parent.remove(&id) {
                stack.extend(children);
            }
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MindmapLayout;
    use jellyflow::{CanvasPoint, Graph, Node};

    #[test]
    fn radial_markers_inherit_the_tree_mode_and_wing_through_cached_ancestors() {
        let mut graph: Graph = Graph::new();
        let card = || Node::new("card", CanvasPoint::default(), ());
        let root = graph.add_node(card());
        let branch = graph.add_node(
            card()
                .with_branch_parent(root, 0)
                .with_branch_side(Side::Left)
                .with_branch_layout(Mode::Radial),
        );
        let child = graph.add_node(
            card()
                .with_branch_parent(branch, 0)
                .with_branch_side(Side::Right)
                .with_branch_layout(Mode::Radial),
        );
        for (layout, wing) in [
            (MindmapLayout::Bilateral, Some(Side::Left)),
            (MindmapLayout::TopDown, None),
        ] {
            let policy = MindmapPolicy::default().with_layout(layout);
            let mut index = BranchIndex::new(&graph, &policy, Measurements::Authored);
            for id in [branch, child] {
                let info = index.get(id).unwrap();
                assert_eq!((info.mode, info.wing), (layout.branch_layout_mode(), wing));
                assert!(!info.splits());
            }
        }
    }
}
