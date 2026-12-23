use super::geometry::rect_at;
use super::{CanvasPoint, CanvasView, FxHashMap, FxHashSet, NodeId};

impl CanvasView {
    pub fn view_container_rect_overrides(&self) -> &FxHashMap<NodeId, crate::CanvasRect> {
        &self.container_rect_overrides
    }
    pub fn set_view_container_rect_overrides(
        &mut self,
        rects: impl IntoIterator<Item = (NodeId, crate::CanvasRect)>,
    ) -> bool {
        let next: FxHashMap<_, _> = rects
            .into_iter()
            .filter(|(id, r)| {
                self.nodes.get(id).is_some_and(|n| n.is_container) && r.is_positive_finite()
            })
            .collect();
        if self.container_rect_overrides == next {
            return false;
        }
        let ids = self
            .container_rect_overrides
            .keys()
            .chain(next.keys())
            .copied()
            .collect();
        self.container_rect_overrides = next;
        self.refresh_resting(ids);
        true
    }
    pub fn auto_fit_projected_containers<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
        padding: f32,
    ) -> bool {
        self.fit_projected_with_header(source, padding, None)
    }
    pub(crate) fn fit_projected_with_header<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
        padding: f32,
        header: Option<f32>,
    ) -> bool {
        if !padding.is_finite() || padding < 0. {
            return false;
        }
        self.sync_graph(source);
        let mut result = FxHashMap::default();
        let mut pending: Vec<_> = self
            .container_children
            .keys()
            .copied()
            .filter(|id| self.is_node_effectively_visible(*id) && !self.is_container_collapsed(*id))
            .collect();
        // Resolve nested frames bottom-up. Stop if malformed membership contains a cycle.
        while !pending.is_empty() {
            let old = pending.len();
            let waiting: FxHashSet<_> = pending.iter().copied().collect();
            pending.retain(|id| {
                let children = &self.container_children[id];
                if children.iter().any(|c| waiting.contains(c)) {
                    return true;
                }
                let bounds = children
                    .iter()
                    .filter(|c| self.is_node_effectively_visible(**c))
                    .filter_map(|c| {
                        result
                            .get(c)
                            .copied()
                            .or_else(|| self.node_rect(source, *c))
                    })
                    .reduce(|a, b| a.union(b).unwrap_or(a));
                if let Some(rect) = bounds.and_then(|b| {
                    crate::fit_container_rect(
                        None,
                        b,
                        [
                            padding,
                            header
                                .filter(|h| h.is_finite())
                                .unwrap_or_default()
                                .max(padding),
                            padding,
                            padding,
                        ],
                    )
                }) {
                    result.insert(*id, rect);
                }
                false
            });
            if pending.len() == old {
                break;
            }
        }
        // Folded frames and hidden descendants have no expanded content to fit this pass.
        result.extend(
            self.container_rect_overrides
                .iter()
                .filter_map(|(&id, &rect)| {
                    (self.is_container_collapsed(id) || !self.is_node_effectively_visible(id))
                        .then_some((id, rect))
                }),
        );
        self.set_view_container_rect_overrides(result)
    }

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
        self.resting_override_at(id, self.nodes.get(&id)?.origin)
    }

    pub(super) fn resting_override_at(
        &self,
        id: NodeId,
        origin: (f32, f32),
    ) -> Option<CanvasPoint> {
        if let Some(rect) = self.container_rect_overrides.get(&id) {
            return Some(CanvasPoint::new(
                rect.origin.x + rect.size.width * origin.0,
                rect.origin.y + rect.size.height * origin.1,
            ));
        }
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
            let expanded = self
                .container_rect_overrides
                .get(&id)
                .copied()
                .unwrap_or_else(|| {
                    rect_at(
                        next,
                        node.origin,
                        node.sizing.resolve(
                            node.resolved_measurement(self.default_node_size),
                            self.default_node_size,
                        ),
                    )
                });
            if node.pos == next && node.expanded_rect == expanded {
                continue;
            }
            changed.push((id, node.pos, next));
            node.pos = next;
            node.expanded_rect = expanded;
            let rect = if self.collapsed_containers.contains(&id) {
                crate::CanvasRect::new(node.expanded_rect.origin, node.rect.size)
            } else {
                node.expanded_rect
            };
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
            affected.extend(self.container_rect_overrides.drain().map(|(id, _)| id));
        } else {
            for id in removed {
                self.container_rect_overrides.remove(id);
            }
        }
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
