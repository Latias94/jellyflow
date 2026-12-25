use std::collections::{VecDeque, hash_map::Entry};

use rustc_hash::{FxHashMap, FxHashSet};

use crate::geometry::CanvasRect;
use crate::ids::NodeId;
use crate::store::GraphSource;

use super::{CanvasView, InternalNode, OutlineRow};

/// Selects the hierarchy axes used by the outline projection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OutlineOptions {
    pub include_containers: bool,
}

impl OutlineOptions {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            include_containers: false,
        }
    }

    #[must_use]
    pub const fn with_containers(mut self, include_containers: bool) -> Self {
        self.include_containers = include_containers;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VisibilityBlock {
    Folded(NodeId),
    HiddenRange(Option<NodeId>),
}

impl VisibilityBlock {
    pub(super) fn folded(self) -> Option<NodeId> {
        match self {
            Self::Folded(id) => Some(id),
            Self::HiddenRange(_) => None,
        }
    }
}

impl CanvasView {
    pub(crate) fn hierarchy_children(
        &self,
        id: NodeId,
    ) -> impl DoubleEndedIterator<Item = &NodeId> {
        self.branch_children(Some(id))
            .iter()
            .chain(self.summaries_by_parent.get(&id).into_iter().flatten())
    }

    pub(super) fn branch_visibility(
        &self,
        id: NodeId,
        in_scope: bool,
        inherited: Option<VisibilityBlock>,
    ) -> (bool, Option<VisibilityBlock>, Option<VisibilityBlock>) {
        if !in_scope {
            return (false, None, None);
        }
        let Some(node) = self.nodes.get(&id) else {
            return (false, None, inherited);
        };
        let eligible = !node.doc_hidden && !self.is_view_hidden(id);
        let block = inherited.or_else(|| self.summary_block(id));
        let visible = eligible && block.is_none() && node.container_block.is_none();
        let own = block.filter(|b| eligible || b.folded().is_none());
        let children = block
            .or_else(|| (eligible && self.is_collapsed(id)).then_some(VisibilityBlock::Folded(id)));
        (visible, own, children)
    }

    fn summary_block(&self, id: NodeId) -> Option<VisibilityBlock> {
        let summary = self.nodes.get(&id)?.branch_summary.as_ref()?;
        // Targets share the summary's branch parent. The top-down walk already
        // applies the inherited branch block to the summary and its targets.
        if self.focus_root == Some(id)
            || !Self::summary_range_hidden(summary, |target| {
                self.nodes.get(&target).is_some_and(|node| {
                    node.in_focus_scope
                        && !node.doc_hidden
                        && !self.is_view_hidden(target)
                        && node.container_block.is_none()
                })
            })
        {
            return None;
        }
        let endpoint = self
            .ancestors(id)
            .into_iter()
            .find(|&ancestor| self.is_node_effectively_visible(ancestor));
        Some(VisibilityBlock::HiddenRange(endpoint))
    }

    pub(crate) fn summary_range_hidden(
        summary: &crate::BranchSummary,
        visible: impl FnMut(NodeId) -> bool,
    ) -> bool {
        !summary.targets.iter().copied().any(visible)
    }

    pub(crate) fn fold_override(&self, node: NodeId) -> Option<bool> {
        self.fold_overrides.get(&node).copied()
    }

    /// Children in outline order, with each summary after its last visible target.
    #[must_use]
    pub fn outline_children(&self, id: NodeId) -> Vec<NodeId> {
        let children = self.branch_children(Some(id));
        let Some(owners) = self.summaries_by_parent.get(&id) else {
            return children.to_vec();
        };
        let mut after = FxHashMap::<NodeId, Vec<NodeId>>::default();
        for &owner in owners {
            let Some(summary) = &self.nodes[&owner].branch_summary else {
                continue;
            };
            if let Some(last) = summary
                .targets
                .iter()
                .copied()
                .filter(|&target| self.is_node_effectively_visible(target))
                .max_by_key(|target| (self.nodes[target].sibling_order, *target))
            {
                after.entry(last).or_default().push(owner);
            }
        }
        let mut result = Vec::with_capacity(children.len() + owners.len());
        for &child in children {
            result.push(child);
            if let Some(summaries) = after.remove(&child) {
                result.extend(summaries);
            }
        }
        result
    }

    /// Returns whether `node`'s branch children are effectively collapsed in this view.
    #[must_use]
    pub fn is_collapsed(&self, node: NodeId) -> bool {
        if let Some(&override_val) = self.fold_overrides.get(&node) {
            return override_val;
        }
        self.nodes.get(&node).is_some_and(|n| n.doc_collapsed)
    }

    /// Sets or clears a view-local collapse override for `node` without mutating the document.
    /// Pass `None` to inherit the document's `Node::collapsed` default.
    pub fn set_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        collapsed: Option<bool>,
    ) -> bool {
        self.set_fold_overrides_batch(source, [(node, collapsed)])
    }

    /// Refreshes visibility once for the outermost changed subtrees.
    pub fn set_fold_overrides_batch<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        updates: impl IntoIterator<Item = (NodeId, Option<bool>)>,
    ) -> bool {
        self.set_combined_fold_overrides(source, updates, [])
    }

    /// Stage both axes before pruning selection or projecting routes through folded nodes.
    pub(crate) fn set_combined_fold_overrides<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        updates: impl IntoIterator<Item = (NodeId, Option<bool>)>,
        containers: impl IntoIterator<Item = (NodeId, Option<bool>)>,
    ) -> bool {
        self.sync_if_cold_or_stale(source);
        let mut roots = FxHashSet::default();
        for (node, collapsed) in updates {
            if !self.nodes.contains_key(&node) {
                continue;
            }
            let before = self.is_collapsed(node);
            match collapsed {
                Some(val) => {
                    self.fold_overrides.insert(node, val);
                }
                None => {
                    self.fold_overrides.remove(&node);
                }
            }
            let after = self.is_collapsed(node);
            if before != after {
                roots.insert(node);
            }
        }
        if self.stage_container_folds(containers) {
            self.recompute_visibility_and_folds(source);
            return true;
        }
        if roots.is_empty() {
            return false;
        }
        let selection_size = self.selection_size();
        let mut changed = FxHashSet::default();
        if self.outline_cycle_roots.is_empty()
            && self.collapsed_containers.is_empty()
            && self.view_hidden_nodes.is_empty()
            && self.update_subtrees(&roots, &mut FxHashSet::default(), &mut changed)
        {
            self.touch_scene();
            self.refresh_visibility_edges(source, changed, selection_size);
        } else {
            self.recompute_visibility_and_folds(source);
        }
        true
    }

    /// Walk below existing folds so increasing the depth also opens hidden ancestors.
    pub(crate) fn folds_to_depth(&self, max_depth: usize) -> Vec<(NodeId, Option<bool>)> {
        let roots = self
            .focus_root
            .as_ref()
            .map_or_else(|| self.branch_children(None), std::slice::from_ref);
        let mut stack: Vec<_> = roots
            .iter()
            .chain(&self.outline_cycle_roots)
            .copied()
            .filter(|&id| self.is_node_effectively_visible(id))
            .rev()
            .map(|id| (id, 0))
            .collect();
        let mut visited = FxHashSet::default();
        let mut updates = Vec::new();
        while let Some((id, depth)) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            let mut children = self.hierarchy_children(id).peekable();
            if children.peek().is_some() {
                updates.push((id, Some(depth >= max_depth)));
                stack.extend(children.rev().map(|&child| (child, depth + 1)));
            }
        }
        updates
    }

    /// Toggles `node`'s view-local collapse state without touching document Undo history.
    pub fn toggle_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
    ) -> bool {
        self.sync_if_cold_or_stale(source);
        self.next_fold_state(node)
            .is_some_and(|next| self.set_view_collapsed(source, node, Some(next)))
    }

    pub(crate) fn next_fold_state(&self, node: NodeId) -> Option<bool> {
        let collapsed = self.is_collapsed(node);
        (collapsed || self.has_branch_children(node)).then_some(!collapsed)
    }

    /// Clears all view-local fold overrides so every branch inherits document defaults.
    pub fn clear_view_fold_overrides<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        self.sync_if_cold_or_stale(source);
        if self.fold_overrides.is_empty() {
            return false;
        }
        self.fold_overrides.clear();
        self.recompute_visibility_and_folds(source);
        true
    }

    /// Returns the number of branch descendants currently hidden beneath collapsed node `node`
    /// (suitable for rendering a `+N` collapsed-subtree badge).
    #[must_use]
    pub fn collapsed_descendant_count(&self, node: NodeId) -> usize {
        self.nodes
            .get(&node)
            .map_or(0, |n| n.collapsed_descendant_count)
    }

    /// Returns the active view-local hoist/focus subtree root, if any.
    #[must_use]
    pub fn focus_root(&self) -> Option<NodeId> {
        self.focus_root
    }

    /// Sets or clears the view-local focus hoist root (`Some(node)` hides nodes outside `node`'s
    /// branch subtree without mutating the document).
    pub fn set_focus_root<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: Option<NodeId>,
    ) -> bool {
        self.sync_if_cold_or_stale(source);
        let next = root.filter(|id| self.nodes.contains_key(id));
        if self.focus_root == next {
            return false;
        }
        if !self.is_projected_view() {
            self.replace_resting(None, FxHashMap::default());
        }
        self.focus_root = next;
        self.recompute_visibility_and_folds(source);
        true
    }

    /// Returns the ancestor breadcrumb chain from the top branch root down to `focus_root`
    /// (empty when not hoisted).
    #[must_use]
    pub fn focus_breadcrumbs(&self) -> Vec<NodeId> {
        let Some(root) = self.focus_root else {
            return Vec::new();
        };
        let mut chain = self.ancestors(root);
        chain.reverse();
        chain.push(root);
        chain
    }

    /// Returns `true` if `node` is currently visible (not document-hidden, inside `focus_root`, and
    /// not inside a collapsed ancestor).
    #[must_use]
    pub fn is_node_effectively_visible(&self, node: NodeId) -> bool {
        self.nodes.get(&node).is_some_and(|n| n.effectively_visible)
    }

    /// Resolves a visible endpoint through container and branch folds. Container proxies take
    /// precedence, with branch proxies available when the container chain has no visible endpoint.
    #[must_use]
    pub fn visible_endpoint_or_proxy(&self, node: NodeId) -> Option<NodeId> {
        let internal = self.nodes.get(&node)?;
        if internal.doc_hidden || self.is_view_hidden(node) || !internal.in_focus_scope {
            return None;
        }
        if internal.effectively_visible {
            return Some(node);
        }
        // Most folded endpoints have just one successor. Only a genuine
        // fork needs the depth-first fallback with cycle detection.
        let mut current = node;
        for _ in 0..self.nodes.len() {
            let n = self.nodes.get(&current)?;
            if n.effectively_visible {
                return Some(current);
            }
            if n.doc_hidden || self.is_view_hidden(current) || !n.in_focus_scope {
                return None;
            }
            let branch = n.visibility_block.and_then(|block| match block {
                VisibilityBlock::Folded(id) => Some(id),
                VisibilityBlock::HiddenRange(id) => id,
            });
            if n.container_block.is_some() && branch.is_some() && n.container_block != branch {
                return self.resolve_proxy_fork(current);
            }
            current = n.container_block.or(branch)?;
        }
        None
    }
    fn resolve_proxy_fork(&self, node: NodeId) -> Option<NodeId> {
        // A node can be blocked on both axes. Preserve depth-first precedence
        // while retaining the uncommon fork's storage across endpoint queries.
        thread_local! {
            static FORK: std::cell::RefCell<(FxHashSet<NodeId>, Vec<NodeId>)> = Default::default();
        }
        FORK.with_borrow_mut(|(visited, pending)| {
            visited.clear();
            pending.clear();
            pending.push(node);
            while let Some(id) = pending.pop() {
                if !visited.insert(id) {
                    continue;
                }
                let Some(node) = self.nodes.get(&id) else {
                    continue;
                };
                if node.effectively_visible {
                    return Some(id);
                }
                if node.doc_hidden || self.is_view_hidden(id) || !node.in_focus_scope {
                    continue;
                }
                pending.extend(node.visibility_block.and_then(|block| match block {
                    VisibilityBlock::Folded(id) => Some(id),
                    VisibilityBlock::HiddenRange(endpoint) => endpoint,
                }));
                pending.extend(node.container_block);
            }
            None
        })
    }

    /// Returns `true` if `node` currently has at least one branch child in the synchronized tree.
    #[must_use]
    pub fn has_branch_children(&self, node: NodeId) -> bool {
        self.branch_children
            .get(&Some(node))
            .is_some_and(|children| !children.is_empty())
    }

    /// Builds a flat deterministic outline projection from the visible mindmap branch tree under
    /// `focus_root` (or all top-level roots when unhoisted). Rootless external branch cycles use
    /// their smallest cycle member as a synthetic root.
    #[must_use]
    pub fn build_outline_projection(&self) -> Vec<OutlineRow> {
        self.build_outline_projection_with_options(OutlineOptions::new())
    }

    /// Builds an outline in branch order, optionally nesting branch roots under their containers.
    #[must_use]
    pub fn build_outline_projection_with_options(
        &self,
        options: OutlineOptions,
    ) -> Vec<OutlineRow> {
        let mut rows = Vec::new();
        let mut container_children = FxHashMap::<NodeId, Vec<NodeId>>::default();
        if options.include_containers {
            for &root in self.branch_children(None) {
                if let Some(container) = self.outline_container_parent(root) {
                    container_children.entry(container).or_default().push(root);
                }
            }
        }
        let roots = self
            .focus_root
            .as_ref()
            .map_or_else(|| self.branch_children(None), std::slice::from_ref);
        let mut stack: Vec<_> = roots
            .iter()
            .copied()
            .filter(|id| {
                self.focus_root.is_some()
                    || !options.include_containers
                    || self.outline_container_parent(*id).is_none()
            })
            .chain(self.outline_cycle_roots.iter().copied())
            .map(|node| (node, 0, None))
            .rev()
            .collect();
        let mut visited = FxHashSet::default();
        let mut sibling_counts = FxHashMap::<Option<NodeId>, usize>::default();
        if options.include_containers && self.focus_root.is_none() {
            let mut reached = FxHashSet::default();
            let mut scan: Vec<_> = stack.iter().map(|&(id, _, _)| id).collect();
            while let Some(id) = scan.pop() {
                if reached.insert(id) {
                    scan.extend(self.hierarchy_children(id).copied());
                    scan.extend(container_children.get(&id).into_iter().flatten().copied());
                }
            }
            let mut cycles = self.find_cycle_roots(&reached, |id, node| {
                node.hierarchy_parent()
                    .filter(|parent| *parent != id && self.nodes.contains_key(parent))
                    .or_else(|| self.outline_container_parent(id))
            });
            cycles.reverse();
            stack.splice(0..0, cycles.into_iter().map(|id| (id, 0, None)));
        }
        while let Some((node, depth, parent)) = stack.pop() {
            if !visited.insert(node) {
                continue;
            }
            let Some(internal) = self.nodes.get(&node).filter(|node| node.in_focus_scope) else {
                continue;
            };
            let mut children = self.outline_children(node);
            children.extend(container_children.get(&node).into_iter().flatten().copied());
            let (child_depth, child_parent) = if internal.effectively_visible {
                let branch_collapsed = self.is_collapsed(node);
                let container_collapsed =
                    options.include_containers && self.is_container_collapsed(node);
                let sibling_index = sibling_counts.entry(parent).or_default();
                rows.push(OutlineRow {
                    node,
                    depth,
                    parent,
                    sibling_index: *sibling_index,
                    has_children: children.iter().any(|child| !visited.contains(child)),
                    collapsed: branch_collapsed || container_collapsed,
                    collapsed_descendant_count: internal.collapsed_descendant_count
                        + if options.include_containers {
                            internal.collapsed_member_count
                        } else {
                            0
                        },
                    selected: self.selection.nodes.contains(&node),
                    is_focus_root: self.focus_root == Some(node),
                });
                *sibling_index += 1;
                if branch_collapsed && !options.include_containers {
                    continue;
                }
                (depth + 1, Some(node))
            } else {
                (depth, parent)
            };
            stack.extend(
                children
                    .iter()
                    .copied()
                    .rev()
                    .map(|child| (child, child_depth, child_parent)),
            );
        }
        rows
    }

    fn outline_container_parent(&self, node: NodeId) -> Option<NodeId> {
        let container = self.nodes.get(&node)?.container?;
        (container != node && self.nodes.get(&container).is_some_and(|n| n.in_focus_scope))
            .then_some(container)
    }

    /// Returns ordered branch children of `parent` (`None` for branch roots).
    #[must_use]
    pub fn branch_children(&self, parent: Option<NodeId>) -> &[NodeId] {
        self.branch_children
            .get(&parent)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn branch_child_index(
        &self,
        parent: Option<NodeId>,
        child: NodeId,
    ) -> Option<usize> {
        let key = |id: &NodeId| self.nodes.get(id).map(|node| (node.sibling_order, *id));
        let child_key = key(&child)?;
        self.branch_children(parent)
            .binary_search_by_key(&Some(child_key), key)
            .ok()
    }

    /// Returns direct container children explicitly assigned to `container`.
    #[must_use]
    pub fn container_children(&self, container: NodeId) -> &[NodeId] {
        self.container_children
            .get(&container)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Share ancestry checks across all roots of a single selection.
    pub(crate) fn selected_ancestor<'a>(
        &'a self,
        selected: &'a FxHashSet<NodeId>,
    ) -> impl FnMut(NodeId) -> bool + 'a {
        let mut memo = FxHashMap::default();
        let mut path = Vec::new();
        move |id| {
            let mut current = id;
            let found = loop {
                let Some(parent) = self
                    .nodes
                    .get(&current)
                    .and_then(super::InternalNode::hierarchy_parent)
                else {
                    break false;
                };
                if parent == id || path.len() >= self.nodes.len() {
                    break false;
                }
                if selected.contains(&parent) {
                    break true;
                }
                if let Some(&answer) = memo.get(&parent) {
                    break answer;
                }
                path.push(parent);
                current = parent;
            };
            for node in path.drain(..) {
                memo.insert(node, found);
            }
            found
        }
    }

    /// Returns the branch ancestor chain starting from `node`'s immediate `branch_parent` up to
    /// the top branch root.
    #[must_use]
    pub fn ancestors(&self, node: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        seen.insert(node);
        let mut cursor = self
            .nodes
            .get(&node)
            .and_then(super::InternalNode::hierarchy_parent);
        while let Some(parent) = cursor {
            if !seen.insert(parent) || !self.nodes.contains_key(&parent) {
                break;
            }
            out.push(parent);
            cursor = self
                .nodes
                .get(&parent)
                .and_then(super::InternalNode::hierarchy_parent);
        }
        out
    }

    /// Returns all branch descendants of `root` in deterministic depth-first order (excluding `root`).
    #[must_use]
    pub fn descendants(&self, root: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        seen.insert(root);
        let mut stack: Vec<NodeId> = self.hierarchy_children(root).rev().copied().collect();
        while let Some(cur) = stack.pop() {
            if !seen.insert(cur) {
                continue;
            }
            out.push(cur);
            for &child in self.hierarchy_children(cur).rev() {
                stack.push(child);
            }
        }
        out
    }

    /// Computes union canvas bounds of `root` and all its effectively visible branch descendants.
    #[must_use]
    pub fn subtree_bounds<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        root: NodeId,
    ) -> Option<CanvasRect> {
        let mut ids = vec![root];
        ids.extend(self.descendants(root));
        self.visible_node_bounds(source, ids.into_iter())
    }

    /// Topological navigation: returns `node`'s visible `branch_parent` (within `focus_root`).
    #[must_use]
    pub fn navigate_parent(&self, node: NodeId) -> Option<NodeId> {
        if self.focus_root == Some(node) {
            return None;
        }
        let parent = self.nodes.get(&node)?.hierarchy_parent()?;
        self.is_node_effectively_visible(parent).then_some(parent)
    }

    /// Topological navigation: returns `node`'s first effectively visible branch child.
    #[must_use]
    pub fn navigate_first_child(&self, node: NodeId) -> Option<NodeId> {
        if self.is_collapsed(node) {
            return None;
        }
        self.branch_children(Some(node))
            .iter()
            .copied()
            .find(|&id| self.is_node_effectively_visible(id))
    }

    /// Topological navigation: returns `node`'s previous visible sibling under the same `branch_parent`.
    #[must_use]
    pub fn navigate_prev_sibling(&self, node: NodeId) -> Option<NodeId> {
        let parent = self.nodes.get(&node)?.branch_parent;
        let siblings = self.branch_children(parent);
        let pos = siblings.iter().position(|&id| id == node)?;
        siblings[..pos]
            .iter()
            .rev()
            .copied()
            .find(|&id| self.is_node_effectively_visible(id))
    }

    /// Topological navigation: returns `node`'s next visible sibling under the same `branch_parent`.
    #[must_use]
    pub fn navigate_next_sibling(&self, node: NodeId) -> Option<NodeId> {
        let parent = self.nodes.get(&node)?.branch_parent;
        let siblings = self.branch_children(parent);
        let pos = siblings.iter().position(|&id| id == node)?;
        siblings[pos + 1..]
            .iter()
            .copied()
            .find(|&id| self.is_node_effectively_visible(id))
    }

    pub(super) fn recompute_visibility_and_folds<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.focus_root = self.focus_root.filter(|id| self.nodes.contains_key(id));
        self.touch_scene();
        let selection_size = self.selection_size();
        let cross_axis = !self.collapsed_containers.is_empty();
        let mut changed = FxHashSet::default();
        self.rebuild_hierarchy_and_visibility(&mut changed);
        if cross_axis || !self.collapsed_containers.is_empty() {
            changed.extend(self.nodes.iter().filter_map(|(&id, node)| {
                (node.visibility_block.is_some() || node.container_block.is_some()).then_some(id)
            }));
        }
        self.refresh_visibility_edges(source, changed, selection_size);
    }

    fn refresh_visibility_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        changed: FxHashSet<NodeId>,
        selection_size: usize,
    ) {
        self.invalidate_emphasis();
        self.cached_content_bounds = None;
        self.prune_node_selection();

        if !self.projected_scopes.is_empty() {
            self.recompute_projected_hulls_from_scopes();
        }
        self.refresh_hulls(changed.iter().copied());
        self.refresh_structural_nodes(changed.iter().copied());
        let mut pair_changed = FxHashSet::default();
        let incident: FxHashSet<_> = changed
            .iter()
            .flat_map(|id| {
                self.node_document_edges
                    .get(id)
                    .into_iter()
                    .flatten()
                    .copied()
            })
            .collect();
        for id in incident {
            if let Some(edge) = source.edge(id) {
                let fp = self.edge_fingerprint(source, &edge);
                self.update_edge_projection(
                    &edge,
                    fp.effective_source.zip(fp.effective_target),
                    &mut pair_changed,
                );
                self.edge_fingerprints.insert(id, fp);
                self.dirty_edges.insert(id);
            }
        }
        self.invalidate_parallel_routes(pair_changed);
        self.prune_edge_selection();
        if self.selection_size() != selection_size {
            self.advance_selection();
        }
    }

    pub(crate) fn prune_node_selection(&mut self) {
        let nodes = &self.nodes;
        self.selection
            .nodes
            .retain(|id| nodes.get(id).is_some_and(|n| n.effectively_visible));
    }

    pub(super) fn rebuild_hierarchy_and_visibility(
        &mut self,
        changed_nodes: &mut FxHashSet<NodeId>,
    ) {
        self.branch_children.clear();
        self.summaries_by_parent.clear();
        self.summaries_by_target.clear();
        self.container_children.clear();

        let mut branch_map: FxHashMap<Option<NodeId>, Vec<(i64, NodeId)>> = FxHashMap::default();
        for (&id, node) in &self.nodes {
            let parent = node
                .branch_parent
                .filter(|p| *p != id && self.nodes.contains_key(p));
            if let Some(summary) = &node.branch_summary {
                self.summaries_by_parent
                    .entry(summary.parent)
                    .or_default()
                    .push(id);
                for &target in &summary.targets {
                    self.summaries_by_target.entry(target).or_default().push(id);
                }
            } else {
                branch_map
                    .entry(parent)
                    .or_default()
                    .push((node.sibling_order, id));
            }
            if let Some(cid) = node
                .container
                .filter(|c| *c != id && self.nodes.contains_key(c))
            {
                self.container_children.entry(cid).or_default().push(id);
            }
        }
        for (parent, mut list) in branch_map {
            list.sort_unstable();
            self.branch_children
                .insert(parent, list.into_iter().map(|(_, id)| id).collect());
        }
        for children in self
            .container_children
            .values_mut()
            .chain(self.summaries_by_parent.values_mut())
            .chain(self.summaries_by_target.values_mut())
        {
            children.sort_unstable();
        }

        // A hoisted subtree still inherits orientation from its document ancestors.
        if let Some(root) = self.focus_root {
            for id in self.ancestors(root).into_iter().rev() {
                self.update_branch_context(id);
            }
        }
        // Compute focus scope.
        let mut focus_set: Option<FxHashSet<NodeId>> = None;
        if let Some(root) = self.focus_root.filter(|id| self.nodes.contains_key(id)) {
            let mut scope = FxHashSet::default();
            let mut queue = VecDeque::from([root]);
            while let Some(cur) = queue.pop_front() {
                if !scope.insert(cur) {
                    continue;
                }
                queue.extend(self.hierarchy_children(cur).copied());
            }
            focus_set = Some(scope);
        }

        // Reset derived visibility fields before top-down walk.
        let prev_vis: FxHashMap<_, _> = self
            .nodes
            .iter()
            .map(|(&id, node)| {
                (
                    id,
                    (
                        node.effectively_visible,
                        node.visibility_block,
                        node.container_block,
                        node.in_focus_scope,
                    ),
                )
            })
            .collect();
        self.collapsed_containers = self
            .nodes
            .iter()
            .filter_map(|(&id, node)| {
                self.container_fold_override(id)
                    .unwrap_or(node.doc_container_collapsed)
                    .then_some(id)
            })
            .collect();
        let rects: Vec<_> = self
            .nodes
            .iter()
            .filter_map(|(&id, node)| {
                let rect = if self.is_container_collapsed(id) {
                    self.folded_rect(id, node.expanded_rect)
                } else {
                    node.expanded_rect
                };
                (rect != node.rect).then_some((id, rect))
            })
            .collect();
        for (id, rect) in rects {
            self.nodes.get_mut(&id).unwrap().rect = rect;
            self.invalidate_node_ports(id);
            changed_nodes.insert(id);
        }

        for (&id, node) in &mut self.nodes {
            node.in_focus_scope = focus_set.as_ref().is_none_or(|s| s.contains(&id));
            node.effectively_visible = false;
            node.collapsed_descendant_count = 0;
            node.visibility_block = None;
            node.container_block = None;
            node.collapsed_member_count = 0;
        }
        self.walk_container_visibility();

        // Top-down traversal from focus_root (if hoisted) or from top-level branch roots.
        let start_roots: Vec<NodeId> = if let Some(root) = self.focus_root {
            vec![root]
        } else {
            self.branch_children.get(&None).cloned().unwrap_or_default()
        };

        let mut visited = FxHashSet::default();
        let mut stack: Vec<(NodeId, Option<VisibilityBlock>)> = Vec::new();
        for &r in start_roots.iter().rev() {
            stack.push((r, None));
        }

        self.outline_cycle_roots.clear();
        self.walk_branch_visibility(&mut stack, &mut visited);
        if self.focus_root.is_none() && visited.len() < self.nodes.len() {
            self.outline_cycle_roots =
                self.find_cycle_roots(&visited, |_, node| node.hierarchy_parent());
            stack.extend(self.outline_cycle_roots.iter().rev().map(|&id| (id, None)));
            self.walk_branch_visibility(&mut stack, &mut visited);
        }

        let counts: Vec<_> = self
            .nodes
            .iter()
            .filter_map(|(&id, node)| {
                if !node.in_focus_scope || node.doc_hidden || self.is_view_hidden(id) {
                    return None;
                }
                node.container_block
                    .filter(|&container| self.is_node_effectively_visible(container))
            })
            .collect();
        for id in counts {
            self.nodes.get_mut(&id).unwrap().collapsed_member_count += 1;
        }

        // Sync spatial index & collect changed visibility nodes.
        self.effectively_visible_nodes = 0;
        for (&id, node) in &self.nodes {
            let now = (
                node.effectively_visible,
                node.visibility_block,
                node.container_block,
                node.in_focus_scope,
            );
            if prev_vis.get(&id).copied() != Some(now) {
                changed_nodes.insert(id);
            }
            if node.effectively_visible {
                self.effectively_visible_nodes += 1;
                self.node_index.upsert(id, node.rect);
            } else {
                self.node_index.remove(id);
            }
        }
    }

    fn walk_branch_visibility(
        &mut self,
        stack: &mut Vec<(NodeId, Option<VisibilityBlock>)>,
        visited: &mut FxHashSet<NodeId>,
    ) {
        while let Some((id, collapsed_proxy)) = stack.pop() {
            let Some(in_focus_scope) = self.nodes.get(&id).map(|node| node.in_focus_scope) else {
                continue;
            };
            if !visited.insert(id) {
                continue;
            }
            self.update_branch_context(id);
            let (visible, block, next_proxy) =
                self.branch_visibility(id, in_focus_scope, collapsed_proxy);
            let Some(node) = self.nodes.get_mut(&id) else {
                continue;
            };
            node.effectively_visible = visible;
            node.visibility_block = block;
            if let Some(VisibilityBlock::Folded(proxy)) = block
                && let Some(parent) = self.nodes.get_mut(&proxy)
            {
                parent.collapsed_descendant_count += 1;
            }
            stack.extend(
                self.hierarchy_children(id)
                    .rev()
                    .map(|&child| (child, next_proxy)),
            );
        }
    }

    fn walk_container_visibility(&mut self) {
        if self.collapsed_containers.is_empty() {
            return;
        }
        let container_parent = |id, node: &InternalNode| {
            node.container
                .filter(|parent| *parent != id && self.nodes.contains_key(parent))
        };
        let mut stack = self
            .nodes
            .iter()
            .filter_map(|(&id, node)| container_parent(id, node).is_none().then_some((id, None)))
            .collect::<Vec<_>>();
        let mut visited = FxHashSet::default();
        self.walk_container_roots(&mut stack, &mut visited);
        if visited.len() < self.nodes.len() {
            let roots = self.find_cycle_roots(&visited, |_, node| node.container);
            stack.extend(roots.into_iter().map(|id| (id, None)));
            self.walk_container_roots(&mut stack, &mut visited);
        }
    }

    fn walk_container_roots(
        &mut self,
        stack: &mut Vec<(NodeId, Option<NodeId>)>,
        visited: &mut FxHashSet<NodeId>,
    ) {
        while let Some((id, inherited)) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            let collapsed = self.is_container_collapsed(id);
            let node = self.nodes.get_mut(&id).unwrap();
            node.container_block = inherited.filter(|_| node.in_focus_scope);
            let next = inherited.or_else(|| (node.in_focus_scope && collapsed).then_some(id));
            stack.extend(
                self.container_children(id)
                    .iter()
                    .map(|&child| (child, next)),
            );
        }
    }

    fn find_cycle_roots(
        &self,
        reached: &FxHashSet<NodeId>,
        parent: impl Fn(NodeId, &InternalNode) -> Option<NodeId>,
    ) -> Vec<NodeId> {
        let mut roots = Vec::new();
        let mut path = Vec::new();
        let mut positions = FxHashMap::default();
        for &start in self.nodes.keys().filter(|id| !reached.contains(*id)) {
            let mut cursor = Some(start);
            while let Some((id, node)) = cursor
                .filter(|id| !reached.contains(id))
                .and_then(|id| self.nodes.get(&id).map(|node| (id, node)))
            {
                match positions.entry(id) {
                    Entry::Occupied(entry) => {
                        let &(path_start, index) = entry.get();
                        if path_start == start {
                            roots.extend(path[index..].iter().min().copied());
                        }
                        break;
                    }
                    Entry::Vacant(entry) => {
                        entry.insert((start, path.len()));
                        path.push(id);
                    }
                }
                cursor = parent(id, node);
            }
            path.clear();
        }
        roots.sort_unstable();
        roots
    }
}

#[test]
fn fast_and_full_fold_pruning_retire_the_lineage_cursor() {
    use crate::{CanvasPoint, Edge, Graph, Node, SelectionMode};
    let mut g: Graph = Graph::new();
    let parent = g.add_node(Node::new("card", CanvasPoint::default(), ()));
    let hidden = g.add_node(Node::new("card", CanvasPoint::default(), ()));
    for y in [100., 200.] {
        let child = g.add_node(
            Node::new("card", CanvasPoint::new(300., y), ()).with_branch_parent(parent, 0),
        );
        g.add_edge(Edge::between_nodes(parent, child));
    }
    for full in [false, true] {
        let mut view = CanvasView::new();
        view.sync_graph(&g);
        if full {
            view.set_view_node_hidden(&g, hidden, true);
        }
        view.selection.select_node(parent, SelectionMode::Replace);
        let child = view.navigate_lineage(&g, &g.policy(), false).unwrap();
        view.selection.select_node(child, SelectionMode::Replace);
        assert!(view.lineage.is_some());
        let before = view.revisions().selection;
        view.set_view_collapsed(&g, parent, Some(true));
        assert!(view.lineage.is_none() && view.selection().nodes.is_empty());
        assert_eq!(view.revisions().selection, before + 1);
    }
}
