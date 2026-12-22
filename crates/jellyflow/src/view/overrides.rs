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
    pub fn set_view_layout_overrides(
        &mut self,
        root: NodeId,
        map: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) {
        self.replace_resting(Some(root), map.into_iter().collect());
    }

    pub(crate) fn collect_layouts<M: IntoIterator<Item = (NodeId, CanvasPoint)>>(
        layouts: impl IntoIterator<Item = (NodeId, M)>,
    ) -> std::collections::BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>> {
        layouts
            .into_iter()
            .map(|(root, positions)| (root, positions.into_iter().collect()))
            .collect()
    }

    pub fn replace_all_resting_overrides<M: IntoIterator<Item = (NodeId, CanvasPoint)>>(
        &mut self,
        layouts: impl IntoIterator<Item = (NodeId, M)>,
    ) {
        self.replace_all_resting(Self::collect_layouts(layouts));
    }

    pub fn set_drag_preview_overrides(
        &mut self,
        map: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> bool {
        let map = map
            .into_iter()
            .filter(|(id, p)| p.is_finite() && self.is_node_effectively_visible(*id))
            .collect();
        if self.drag_preview_overrides == map {
            return false;
        }
        self.drag_preview_overrides = map;
        self.advance_scene_rev();
        true
    }

    pub(super) fn resting_override(&self, id: NodeId) -> Option<CanvasPoint> {
        // Overlapping roots retain the previous greatest-root precedence.
        self.resting_roots
            .get(&id)?
            .last_key_value()
            .map(|(_, pos)| *pos)
    }

    fn remove_resting_root(&mut self, root: NodeId, affected: &mut FxHashSet<NodeId>) {
        if let Some(old) = self.view_layout_overrides.remove(&root) {
            for id in old.into_keys() {
                affected.insert(id);
                if let Some(roots) = self.resting_roots.get_mut(&id) {
                    roots.remove(&root);
                    if roots.is_empty() {
                        self.resting_roots.remove(&id);
                    }
                }
            }
        }
    }

    pub(crate) fn replace_resting(
        &mut self,
        root: Option<NodeId>,
        mut map: FxHashMap<NodeId, CanvasPoint>,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        let mut ids = FxHashSet::default();
        if let Some(root) = root {
            self.remove_resting_root(root, &mut ids);
            if self.index_resting(root, &mut map, &mut ids) {
                self.view_layout_overrides.insert(root, map);
            }
        } else {
            ids.extend(self.resting_roots.drain().map(|(id, _)| id));
            self.view_layout_overrides.clear();
        }
        self.refresh_resting(ids)
    }

    fn index_resting(
        &mut self,
        root: NodeId,
        map: &mut FxHashMap<NodeId, CanvasPoint>,
        ids: &mut FxHashSet<NodeId>,
    ) -> bool {
        if !self.nodes.contains_key(&root) {
            return false;
        }
        map.retain(|id, p| {
            self.nodes.get(id).is_some_and(|node| {
                rect_at(*p, node.origin, node.expanded_rect.size).is_positive_finite()
            })
        });
        for (&id, &pos) in map.iter() {
            self.resting_roots.entry(id).or_default().insert(root, pos);
            ids.insert(id);
        }
        !map.is_empty()
    }

    pub(crate) fn replace_all_resting(
        &mut self,
        mut layouts: std::collections::BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>>,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        let mut ids = self.resting_roots.drain().map(|(id, _)| id).collect();
        layouts.retain(|&root, map| self.index_resting(root, map, &mut ids));
        self.view_layout_overrides = layouts;
        self.refresh_resting(ids)
    }

    fn refresh_resting(
        &mut self,
        ids: FxHashSet<NodeId>,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        let changed = self.reposition_resting(ids);
        self.index_dirty_edges();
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
            node.expanded_rect = rect_at(next, node.origin, node.expanded_rect.size);
            let rect = crate::CanvasRect::new(node.expanded_rect.origin, node.rect.size);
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
            self.resting_roots.clear();
            for map in std::mem::take(&mut self.view_layout_overrides).into_values() {
                affected.extend(map.into_keys());
            }
        }
        for &id in removed {
            self.drag_preview_overrides.remove(&id);
            self.remove_resting_root(id, &mut affected);
            if let Some(roots) = self.resting_roots.remove(&id) {
                for root in roots.into_keys() {
                    if let Some(map) = self.view_layout_overrides.get_mut(&root) {
                        map.remove(&id);
                    }
                }
            }
        }
        moved.extend(
            self.reposition_resting(affected)
                .into_iter()
                .map(|(id, _, _)| id),
        );
    }
}
