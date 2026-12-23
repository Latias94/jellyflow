use rustc_hash::{FxHashMap, FxHashSet};

use crate::{CanvasRect, CanvasSize, CollapsedContainerSizing, GraphSource, NodeId};

use super::CanvasView;

impl CanvasView {
    #[must_use]
    pub fn is_container_collapsed(&self, node: NodeId) -> bool {
        self.collapsed_containers.contains(&node)
    }

    #[must_use]
    pub fn collapsed_member_count(&self, node: NodeId) -> usize {
        self.nodes
            .get(&node)
            .map_or(0, |node| node.collapsed_member_count)
    }

    #[must_use]
    pub fn visible_descendant_count(&self, node: NodeId) -> usize {
        self.node_query.with(|scratch| {
            scratch.reset();
            scratch.push_unique(node);
            let mut n = 0;
            let mut i = 0;
            while i < scratch.keys.len() {
                let parent = scratch.keys[i];
                i += 1;
                if parent != node && self.is_node_effectively_visible(parent) {
                    n += 1
                }
                for &id in self.hierarchy_children(parent) {
                    scratch.push_unique(id)
                }
            }
            n
        })
    }

    #[must_use]
    pub fn container_fold_override(&self, node: NodeId) -> Option<bool> {
        self.container_fold_overrides.get(&node).copied()
    }

    /// Pass None to inherit the document fold state.
    pub fn set_view_container_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
        collapsed: Option<bool>,
    ) -> bool {
        self.set_container_fold_overrides_batch(source, [(container, collapsed)])
    }

    /// Applies all overrides before reprojecting container and branch visibility.
    pub fn set_container_fold_overrides_batch<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        updates: impl IntoIterator<Item = (NodeId, Option<bool>)>,
    ) -> bool {
        self.set_combined_fold_overrides(source, [], updates)
    }

    pub(super) fn stage_container_folds(
        &mut self,
        updates: impl IntoIterator<Item = (NodeId, Option<bool>)>,
    ) -> bool {
        let updates: FxHashMap<_, _> = updates.into_iter().collect();
        let mut changed = false;
        for (id, value) in updates {
            if !self.nodes.contains_key(&id) || self.container_fold_override(id) == value {
                continue;
            }
            if let Some(value) = value {
                self.container_fold_overrides.insert(id, value);
            } else {
                self.container_fold_overrides.remove(&id);
            }
            changed = true;
        }
        changed
    }

    pub fn toggle_view_container_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
    ) -> bool {
        self.sync_if_cold_or_stale(source);
        let collapsed = self.is_container_collapsed(container);
        (collapsed
            || self
                .nodes
                .get(&container)
                .is_some_and(|node| node.is_container)
            || !self.container_children(container).is_empty())
            && self.set_view_container_collapsed(source, container, Some(!collapsed))
    }

    pub fn clear_view_container_fold_overrides<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
    ) -> bool {
        self.sync_if_cold_or_stale(source);
        if self.container_fold_overrides.is_empty() {
            return false;
        }
        self.container_fold_overrides.clear();
        self.recompute_visibility_and_folds(source);
        true
    }

    /// Overrides the folded header size for one container. Pass None to use the scene setting.
    pub fn set_collapsed_container_size<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
        size: Option<CanvasSize>,
    ) -> bool {
        self.sync_if_cold_or_stale(source);
        let Some(node) = self.nodes.get(&container) else {
            return false;
        };
        if size.is_some_and(|size| {
            !CanvasRect::new(node.expanded_rect.origin, size).is_positive_finite()
        }) || self.collapsed_container_sizes.get(&container).copied() == size
        {
            return false;
        }
        if let Some(size) = size {
            self.collapsed_container_sizes.insert(container, size);
        } else {
            self.collapsed_container_sizes.remove(&container);
        }
        self.refresh_collapsed_rects([container]);
        true
    }

    pub(crate) fn set_collapsed_container_sizing(&mut self, sizing: CollapsedContainerSizing) {
        if self.collapsed_container_sizing != sizing {
            self.collapsed_container_sizing = sizing;
            let ids: Vec<_> = self.collapsed_containers.iter().copied().collect();
            self.refresh_collapsed_rects(ids);
        }
    }

    fn refresh_collapsed_rects(&mut self, nodes: impl IntoIterator<Item = NodeId>) {
        let mut changed = Vec::new();
        for id in nodes {
            if !self.is_container_collapsed(id) {
                continue;
            }
            let rect = self.folded_rect(id, self.nodes[&id].expanded_rect);
            let node = self.nodes.get_mut(&id).unwrap();
            if node.rect == rect {
                continue;
            }
            node.rect = rect;
            if node.effectively_visible {
                self.node_index.upsert(id, rect);
            }
            self.invalidate_node_ports(id);
            self.dirty_edges.extend(
                self.node_route_edges
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .copied(),
            );
            changed.push(id);
        }
        if !changed.is_empty() {
            self.refresh_hulls(changed.iter().copied());
            self.refresh_structural_nodes(changed);
            self.index_dirty_edges();
            self.touch_scene();
        }
    }

    pub(super) fn folded_rect(&self, id: NodeId, expanded: CanvasRect) -> CanvasRect {
        let size = self
            .collapsed_container_sizes
            .get(&id)
            .copied()
            .unwrap_or_else(|| self.collapsed_container_sizing.resolve(expanded.size));
        let folded = CanvasRect::new(expanded.origin, size);
        if folded.is_positive_finite() {
            folded
        } else {
            expanded
        }
    }

    /// Canonical bounds in the current resting layout, including the expanded size of a folded frame.
    #[must_use]
    pub fn expanded_node_rect(&self, node: NodeId) -> Option<CanvasRect> {
        self.nodes.get(&node).map(|node| node.expanded_rect)
    }

    /// Resolved folded header bounds in the current resting layout, whether or not the
    /// container is currently collapsed.
    #[must_use]
    pub fn collapsed_container_rect(&self, node: NodeId) -> Option<CanvasRect> {
        let expanded = self.nodes.get(&node)?.expanded_rect;
        Some(self.folded_rect(node, expanded))
    }

    /// Enclosing containers, starting with the nearest owner.
    #[must_use]
    pub fn container_ancestors(&self, node: NodeId) -> Vec<NodeId> {
        let mut ancestors = Vec::new();
        let mut visited = FxHashSet::default();
        visited.insert(node);
        let mut cursor = node;
        while let Some(owner) = self.nodes.get(&cursor).and_then(|node| node.container) {
            if !visited.insert(owner) || !self.nodes.contains_key(&owner) {
                break;
            }
            ancestors.push(owner);
            cursor = owner;
        }
        ancestors
    }

    /// Explicit direct and nested members in deterministic depth-first order.
    #[must_use]
    pub fn container_descendants(&self, container: NodeId) -> Vec<NodeId> {
        let mut descendants = Vec::new();
        let mut visited = FxHashSet::default();
        visited.insert(container);
        let mut stack: Vec<_> = self
            .container_children(container)
            .iter()
            .rev()
            .copied()
            .collect();
        while let Some(id) = stack.pop() {
            if visited.insert(id) {
                descendants.push(id);
                stack.extend(self.container_children(id).iter().rev().copied());
            }
        }
        descendants
    }

    #[must_use]
    pub fn is_view_hidden(&self, node: NodeId) -> bool {
        self.view_hidden_nodes.contains(&node)
    }

    pub fn set_view_hidden_nodes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        hidden: impl IntoIterator<Item = NodeId>,
    ) -> bool {
        self.sync_if_cold_or_stale(source);
        let hidden = hidden
            .into_iter()
            .filter(|id| self.nodes.contains_key(id))
            .collect();
        if self.view_hidden_nodes == hidden {
            return false;
        }
        self.view_hidden_nodes = hidden;
        self.recompute_visibility_and_folds(source);
        true
    }

    pub fn set_view_node_hidden<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        hidden: bool,
    ) -> bool {
        self.sync_if_cold_or_stale(source);
        if !self.nodes.contains_key(&node) {
            return false;
        }
        let changed = if hidden {
            self.view_hidden_nodes.insert(node)
        } else {
            self.view_hidden_nodes.remove(&node)
        };
        if changed {
            self.recompute_visibility_and_folds(source);
        }
        changed
    }

    pub fn clear_view_hidden_nodes<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        self.set_view_hidden_nodes(source, [])
    }
}
