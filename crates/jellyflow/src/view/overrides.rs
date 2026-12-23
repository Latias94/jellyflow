use super::geometry::{MEASURE_GEOMETRY_EPSILON, rect_at, sizes_close};
use super::{CanvasPoint, CanvasView, FxHashMap, FxHashSet, NodeId};

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ProjectedScope {
    pub(super) container_rects: FxHashMap<NodeId, crate::CanvasRect>,
    pub(super) derived_routes: FxHashMap<crate::EdgeId, crate::DerivedEdgeRoute>,
}

impl CanvasView {
    pub fn view_container_rect_overrides(&self) -> &FxHashMap<NodeId, crate::CanvasRect> {
        &self.container_rect_overrides
    }
    pub(crate) fn set_projected_view_active(&mut self, active: bool) -> bool {
        if self.projected_view_active == active {
            return false;
        }
        self.projected_view_active = active;
        let rects_changed = !self.recompute_effective_container_rects().is_empty();
        let hulls_changed = self.refresh_projected_hull_visibility();
        rects_changed || hulls_changed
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
        let had_projected_rects = self
            .projected_scopes
            .values()
            .any(|scope| !scope.container_rects.is_empty());
        if self.manual_container_rect_overrides == next && !had_projected_rects {
            return false;
        }
        for scope in self.projected_scopes.values_mut() {
            scope.container_rects.clear();
        }
        self.projected_scopes
            .retain(|_, s| !s.container_rects.is_empty() || !s.derived_routes.is_empty());
        self.manual_container_rect_overrides = next;
        let rects_changed = !self.recompute_effective_container_rects().is_empty();
        let hulls_changed = self.set_projected_hulls(FxHashMap::default());
        rects_changed || hulls_changed
    }
    pub(super) fn recompute_effective_container_rects(
        &mut self,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        let mut next = self.manual_container_rect_overrides.clone();
        if self.projected_view_active {
            for scope in self.projected_scopes.values() {
                for (&id, &rect) in &scope.container_rects {
                    if self.nodes.get(&id).is_some_and(|n| n.is_container)
                        && rect.is_positive_finite()
                    {
                        next.insert(id, rect);
                    }
                }
            }
        }
        if self.container_rect_overrides == next {
            return Vec::new();
        }
        let ids: FxHashSet<_> = self
            .container_rect_overrides
            .keys()
            .chain(next.keys())
            .copied()
            .collect();
        self.container_rect_overrides = next;
        self.refresh_resting(ids)
    }
    pub(super) fn recompute_projected_hulls_from_scopes<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
    ) -> bool {
        let mut frames = FxHashMap::default();
        for scope in self.projected_scopes.values() {
            frames.extend(scope.container_rects.iter().map(|(&id, &rect)| (id, rect)));
        }
        let mut next = FxHashMap::default();
        for (id, rect) in frames {
            if !self.nodes.get(&id).is_some_and(|n| n.is_container) {
                continue;
            }
            let padding = self
                .container_children(id)
                .iter()
                .filter_map(|&child| {
                    if !self.is_node_effectively_visible(child) {
                        return None;
                    }
                    let member = self.node_rect(source, child)?;
                    Some(
                        (member.left() - rect.left())
                            .min(member.top() - rect.top())
                            .min(rect.right() - member.right())
                            .min(rect.bottom() - member.bottom()),
                    )
                })
                .reduce(f32::min)
                .unwrap_or_default()
                .max(0.0);
            next.insert(id, crate::HullOptions::new(padding, padding));
        }
        self.set_projected_hulls(next)
    }
    pub(crate) fn apply_projected_scope_extras<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
        scope_root: NodeId,
        container_rects: impl IntoIterator<Item = (NodeId, crate::CanvasRect)>,
        derived_routes: impl IntoIterator<Item = crate::DerivedEdgeRoute>,
        replace_scope: bool,
    ) -> bool {
        let mut old_routes = Vec::new();
        if replace_scope && let Some(old) = self.projected_scopes.remove(&scope_root) {
            old_routes.extend(old.derived_routes.into_keys());
        }
        let new_rects: FxHashMap<_, _> = container_rects
            .into_iter()
            .filter(|(id, rect)| {
                self.nodes.get(id).is_some_and(|n| n.is_container) && rect.is_positive_finite()
            })
            .collect();
        let new_routes: Vec<_> = derived_routes.into_iter().collect();
        let new_route_edges: FxHashSet<_> = new_routes.iter().map(|r| r.edge).collect();
        if self.nodes.contains_key(&scope_root) && (!new_rects.is_empty() || !new_routes.is_empty())
        {
            let layer = self.projected_scopes.entry(scope_root).or_default();
            layer.container_rects.extend(new_rects);
            for route in new_routes {
                layer.derived_routes.insert(route.edge, route);
            }
        }
        let mut changed = !self.recompute_effective_container_rects().is_empty();
        changed |= self.recompute_projected_hulls_from_scopes(source);
        changed |=
            self.apply_scope_derived_routes(source, scope_root, old_routes, &new_route_edges);
        changed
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
        map: FxHashMap<NodeId, CanvasPoint>,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        self.replace_resting_with_flag(root, map).0
    }

    pub(crate) fn replace_resting_with_flag(
        &mut self,
        root: Option<NodeId>,
        mut map: FxHashMap<NodeId, CanvasPoint>,
    ) -> (Vec<(NodeId, CanvasPoint, CanvasPoint)>, bool) {
        let mut ids = FxHashSet::default();
        let mut extra_changed = false;
        if let Some(root) = root {
            self.remove_resting_root(root, &mut ids);
            if self.index_resting(root, &mut map, &mut ids) {
                self.view_layout_overrides.insert(root, map);
            }
        } else {
            ids.extend(self.resting_roots.drain().map(|(id, _)| id));
            self.view_layout_overrides.clear();
            ids.extend(
                self.manual_container_rect_overrides
                    .drain()
                    .map(|(id, _)| id),
            );
            ids.extend(self.container_rect_overrides.drain().map(|(id, _)| id));
            self.projected_scopes.clear();
            extra_changed |= self.set_projected_hulls(FxHashMap::default());
            extra_changed |= self.remove_scope_owned_derived_routes(None);
        }
        let changes = self.refresh_resting(ids);
        (changes, extra_changed)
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
            let prev_size = node.rect.size;
            changed.push((id, node.pos, next));
            node.pos = next;
            node.expanded_rect = expanded;
            let rect = if self.collapsed_containers.contains(&id) {
                self.folded_rect(id, expanded)
            } else {
                expanded
            };
            let node = self.nodes.get_mut(&id).unwrap();
            node.rect = rect;
            if node.effectively_visible {
                self.node_index.upsert(id, rect);
            }
            if !sizes_close(prev_size, rect.size, MEASURE_GEOMETRY_EPSILON) {
                self.invalidate_node_ports(id);
            } else {
                self.reproject_node_ports(id, rect);
            }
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
            affected.extend(
                self.manual_container_rect_overrides
                    .drain()
                    .map(|(id, _)| id),
            );
            affected.extend(self.container_rect_overrides.drain().map(|(id, _)| id));
            self.projected_scopes.clear();
            self.set_projected_hulls(FxHashMap::default());
            self.remove_scope_owned_derived_routes(None);
        } else {
            let mut scopes_changed = false;
            for id in removed {
                if self.manual_container_rect_overrides.remove(id).is_some() {
                    affected.insert(*id);
                }
                if self.container_rect_overrides.remove(id).is_some() {
                    affected.insert(*id);
                }
                if let Some(old) = self.projected_scopes.remove(id) {
                    scopes_changed = true;
                    affected.extend(old.container_rects.into_keys());
                    self.remove_scope_owned_derived_routes(Some(*id));
                }
                for scope in self.projected_scopes.values_mut() {
                    if scope.container_rects.remove(id).is_some() {
                        scopes_changed = true;
                    }
                }
            }
            if scopes_changed {
                self.projected_scopes
                    .retain(|_, s| !s.container_rects.is_empty() || !s.derived_routes.is_empty());
                let active_frames: FxHashSet<_> = self
                    .projected_scopes
                    .values()
                    .flat_map(|s| s.container_rects.keys().copied())
                    .collect();
                let next_hulls: FxHashMap<_, _> = self
                    .hulls
                    .projected_options
                    .iter()
                    .filter(|(id, _)| active_frames.contains(id))
                    .map(|(&id, &opt)| (id, opt))
                    .collect();
                self.set_projected_hulls(next_hulls);
                let mut next = self.manual_container_rect_overrides.clone();
                if self.projected_view_active {
                    for scope in self.projected_scopes.values() {
                        for (&id, &rect) in &scope.container_rects {
                            if self.nodes.get(&id).is_some_and(|n| n.is_container)
                                && rect.is_positive_finite()
                            {
                                next.insert(id, rect);
                            }
                        }
                    }
                }
                affected.extend(self.container_rect_overrides.keys().copied());
                affected.extend(next.keys().copied());
                self.container_rect_overrides = next;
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
