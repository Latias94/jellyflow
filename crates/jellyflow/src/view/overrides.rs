use super::geometry::rect_at;
use super::{CanvasPoint, CanvasView, FxHashMap, FxHashSet, NodeId};

impl CanvasView {
    #[must_use]
    pub fn doc_pos(&self, id: NodeId) -> Option<CanvasPoint> {
        self.nodes.get(&id).map(|node| node.doc_pos)
    }

    #[must_use]
    pub fn view_resting_pos(&self, id: NodeId) -> Option<CanvasPoint> {
        self.nodes.get(&id).map(|node| node.pos)
    }

    #[must_use]
    pub fn drag_preview_overrides(&self) -> &FxHashMap<NodeId, CanvasPoint> {
        &self.drag_preview_overrides
    }

    /// Resting overrides are transient and intentionally omitted from serialized view state.
    #[must_use]
    pub fn view_layout_overrides(
        &self,
    ) -> &std::collections::BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>> {
        &self.view_layout_overrides
    }

    /// Replaces one root's resting layout without scheduling motion.
    pub fn set_view_layout_overrides(&mut self, root: NodeId, map: FxHashMap<NodeId, CanvasPoint>) {
        self.replace_resting(Some(root), map);
    }

    pub(super) fn resting_override(&self, id: NodeId) -> Option<CanvasPoint> {
        self.view_layout_overrides
            .values()
            .rev()
            .find_map(|map| map.get(&id).copied())
    }

    pub(crate) fn replace_resting(
        &mut self,
        root: Option<NodeId>,
        mut map: FxHashMap<NodeId, CanvasPoint>,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        map.retain(|id, p| {
            self.nodes
                .get(id)
                .is_some_and(|node| rect_at(*p, node.origin, node.rect.size).is_positive_finite())
        });
        let mut ids = FxHashSet::default();
        if let Some(root) = root {
            if let Some(old) = self.view_layout_overrides.remove(&root) {
                ids.extend(old.into_keys());
            }
            if !map.is_empty() && self.nodes.contains_key(&root) {
                ids.extend(map.keys().copied());
                self.view_layout_overrides.insert(root, map);
            }
        } else {
            for old in std::mem::take(&mut self.view_layout_overrides).into_values() {
                ids.extend(old.into_keys());
            }
        }
        let changed = self.reposition_resting(ids);
        self.refresh_hulls(changed.iter().map(|&(id, _, _)| id));
        self.refresh_structural_nodes(changed.iter().map(|&(id, _, _)| id));
        changed
    }

    fn reposition_resting(
        &mut self,
        ids: FxHashSet<NodeId>,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        let mut changed = Vec::new();
        for id in ids {
            let pos = self.resting_override(id);
            let Some(node) = self.nodes.get_mut(&id) else {
                continue;
            };
            let next = pos.unwrap_or(node.doc_pos);
            if node.pos == next {
                continue;
            }
            changed.push((id, node.pos, next));
            node.pos = next;
            let rect = rect_at(next, node.origin, node.rect.size);
            node.rect = rect;
            if node.effectively_visible {
                self.node_index.upsert(id, rect);
            }
            self.reproject_node_ports(id, rect);
            self.dirty_edges.extend(
                self.node_route_edges
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .copied(),
            );
        }
        if !changed.is_empty() {
            self.cached_content_bounds = None;
            self.touch_scene();
        }
        changed
    }

    /// Deletions temporarily leave stale hierarchy links. Only update positions here.
    /// The sync pass projects connectors after it has repaired the hierarchy.
    pub(super) fn forget_overrides(
        &mut self,
        removed: &[NodeId],
        clear_all: bool,
        moved: &mut FxHashSet<NodeId>,
    ) {
        let mut affected = FxHashSet::default();
        if clear_all {
            for map in std::mem::take(&mut self.view_layout_overrides).into_values() {
                affected.extend(map.into_keys());
            }
        }
        for &id in removed {
            self.drag_preview_overrides.remove(&id);
            if let Some(map) = self.view_layout_overrides.remove(&id) {
                affected.extend(map.into_keys());
            }
            for map in self.view_layout_overrides.values_mut() {
                map.remove(&id);
            }
        }
        moved.extend(
            self.reposition_resting(affected)
                .into_iter()
                .map(|(id, _, _)| id),
        );
    }
}
