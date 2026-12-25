use super::geometry::{MEASURE_GEOMETRY_EPSILON, rect_at, sizes_close};
use super::{CanvasPoint, CanvasView, FxHashMap, FxHashSet, NodeId};

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ProjectedScope {
    pub(super) container_rects: FxHashMap<NodeId, crate::CanvasRect>,
    pub(super) derived_routes: FxHashMap<crate::EdgeId, super::StampedDerivedRoute>,
}

/// A route-only scope also locks its root. Route invalidation may remove the
/// last entry independently of position updates, including during lazy queries.
#[derive(Debug, Clone, Default)]
pub(super) struct ProjectedScopes {
    entries: std::collections::BTreeMap<NodeId, ProjectedScope>,
    pub(super) revision: u64,
}
impl std::ops::Deref for ProjectedScopes {
    type Target = std::collections::BTreeMap<NodeId, ProjectedScope>;
    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}
impl<'a> IntoIterator for &'a ProjectedScopes {
    type Item = (&'a NodeId, &'a ProjectedScope);
    type IntoIter = std::collections::btree_map::Iter<'a, NodeId, ProjectedScope>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}
impl ProjectedScopes {
    pub(super) fn values_mut(
        &mut self,
    ) -> std::collections::btree_map::ValuesMut<'_, NodeId, ProjectedScope> {
        self.entries.values_mut()
    }
    pub(super) fn get_mut(&mut self, id: &NodeId) -> Option<&mut ProjectedScope> {
        self.entries.get_mut(id)
    }
    pub(super) fn entry(
        &mut self,
        id: NodeId,
    ) -> std::collections::btree_map::Entry<'_, NodeId, ProjectedScope> {
        let entry = self.entries.entry(id);
        if matches!(entry, std::collections::btree_map::Entry::Vacant(_)) {
            self.revision = self.revision.saturating_add(1);
        }
        entry
    }
    pub(super) fn remove(&mut self, id: &NodeId) -> Option<ProjectedScope> {
        let old = self.entries.remove(id)?;
        self.revision = self.revision.saturating_add(1);
        Some(old)
    }
    pub(super) fn retain(&mut self, keep: impl FnMut(&NodeId, &mut ProjectedScope) -> bool) {
        let before = self.entries.len();
        self.entries.retain(keep);
        if self.entries.len() != before {
            self.revision = self.revision.saturating_add(1);
        }
    }
    pub(super) fn clear(&mut self) {
        if !self.is_empty() {
            self.entries.clear();
            self.revision = self.revision.saturating_add(1);
        }
    }
}
impl FromIterator<(NodeId, ProjectedScope)> for ProjectedScopes {
    fn from_iter<T: IntoIterator<Item = (NodeId, ProjectedScope)>>(iter: T) -> Self {
        Self {
            entries: iter.into_iter().collect(),
            revision: 0,
        }
    }
}

impl CanvasView {
    pub fn view_container_rect_overrides(&self) -> &FxHashMap<NodeId, crate::CanvasRect> {
        &self.container_rect_overrides
    }
    /// The highest-priority scope that supplies the current projected geometry.
    #[must_use]
    pub fn projected_layout_owner(&self, id: NodeId) -> Option<NodeId> {
        if !self.is_projected_view() {
            return None;
        }
        if self.container_rect_overrides.contains_key(&id)
            && let Some((&root, _)) = self
                .projected_scopes
                .iter()
                .rev()
                .find(|(_, scope)| scope.container_rects.contains_key(&id))
        {
            return Some(root);
        }
        self.resting_roots
            .get(&id)?
            .last_key_value()
            .map(|(&root, _)| root)
    }
    pub(crate) fn projected_scope_container_ids(
        &self,
        scope_root: NodeId,
    ) -> impl Iterator<Item = NodeId> + '_ {
        self.projected_scopes
            .get(&scope_root)
            .into_iter()
            .flat_map(|scope| scope.container_rects.keys().copied())
    }
    pub(crate) fn sync_view_interaction_policy(
        &mut self,
        profile: &crate::CanvasProfile,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        let policy = profile.interaction.layout_coordinate_policy;
        let internal = profile.drop.allows_internal_drop();
        let was_active = self.is_projected_view();
        if self.layout_coordinate_policy != policy || self.internal_drop_enabled != internal {
            if self.layout_coordinate_policy != policy {
                self.bump_coordinate_lock_rev();
            }
            self.layout_coordinate_policy = policy;
            self.internal_drop_enabled = internal;
            self.advance_scene_rev();
        }
        let active = self.is_projected_view();
        if active == was_active {
            return Vec::new();
        }
        // Suspend scope-owned routes before reverting container rects so endpoint changes
        // caused by disabling projected frames do not prune suspended scope entries.
        if !active {
            self.recompute_effective_derived_routes();
        }
        let mut affected: FxHashSet<_> = self.resting_roots.drain().map(|(id, _)| id).collect();
        let mut layouts = std::mem::take(&mut self.inactive_layouts);
        self.inactive_layouts = std::mem::take(&mut self.view_layout_overrides);
        layouts.retain(|&root, positions| {
            // A cold profile reset has no nodes yet. Its first full sync prunes missing IDs.
            if self.synced_indexes {
                self.index_resting(root, positions, &mut affected)
            } else {
                self.index_validated_positions(root, positions, &mut affected);
                true
            }
        });
        self.view_layout_overrides = layouts;
        // Validate route stamps only after both frames and positions have switched.
        let changes = self.refresh_container_rects_and_positions(affected);
        if active {
            self.recompute_effective_derived_routes();
            self.recompute_projected_hulls_from_scopes();
        }
        self.refresh_projected_hull_visibility();
        changes
    }
    pub(crate) fn patch_inactive_layout(
        &mut self,
        root: NodeId,
        positions: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
        replace: bool,
    ) {
        self.bump_coordinate_lock_rev();
        let mut map = self.inactive_layouts.remove(&root).unwrap_or_default();
        if replace {
            map.clear();
        }
        map.extend(positions);
        if self.validate_layout(root, &mut map) {
            self.inactive_layouts.insert(root, map);
        }
    }

    pub(super) fn projected_scope_node_rect(&self, id: NodeId) -> Option<crate::CanvasRect> {
        let node = self.nodes.get(&id)?;
        if node.is_container {
            let mut expanded = self.manual_container_rect_overrides.get(&id).copied();
            for scope in self.projected_scopes.values() {
                if let Some(&rect) = scope.container_rects.get(&id)
                    && rect.is_positive_finite()
                {
                    expanded = Some(rect);
                }
            }
            if let Some(expanded) = expanded {
                return Some(if self.collapsed_containers.contains(&id) {
                    self.folded_rect(id, expanded)
                } else {
                    expanded
                });
            }
        }
        if self.is_projected_view() {
            return Some(node.rect);
        }
        // Stamp paused routes against the geometry that will win on resume.
        let pos = self
            .inactive_layouts
            .values()
            .rev()
            .find_map(|positions| positions.get(&id).copied())
            .unwrap_or(node.doc_pos);
        let expanded = rect_at(pos, node.origin, node.expanded_rect.size);
        Some(if self.collapsed_containers.contains(&id) {
            self.folded_rect(id, expanded)
        } else {
            expanded
        })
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
        self.bump_coordinate_lock_rev();
        self.manual_container_rect_overrides = next;
        let rev = self.scene_rev();
        self.recompute_effective_container_rects();
        let rects_changed = rev != self.scene_rev();
        let hulls_changed = self.set_projected_hulls(FxHashMap::default());
        rects_changed || hulls_changed
    }
    pub(super) fn recompute_effective_container_rects(
        &mut self,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        self.refresh_container_rects_and_positions(FxHashSet::default())
    }
    fn refresh_container_rects_and_positions(
        &mut self,
        mut ids: FxHashSet<NodeId>,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        let mut next = self.manual_container_rect_overrides.clone();
        if self.is_projected_view() {
            for scope in self.projected_scopes.values() {
                for (&id, &rect) in &scope.container_rects {
                    if (!self.synced_indexes || self.nodes.get(&id).is_some_and(|n| n.is_container))
                        && rect.is_positive_finite()
                    {
                        next.insert(id, rect);
                    }
                }
            }
        }
        if self.container_rect_overrides == next {
            return if ids.is_empty() {
                Vec::new()
            } else {
                self.refresh_resting(ids)
            };
        }
        ids.extend(
            self.container_rect_overrides
                .keys()
                .chain(next.keys())
                .copied(),
        );
        self.bump_coordinate_lock_rev();
        self.container_rect_overrides = next;
        let changes = self.refresh_resting(ids);
        if changes.is_empty() {
            self.invalidate_projection_membership();
        }
        changes
    }
    pub(super) fn recompute_projected_hulls_from_scopes(&mut self) -> bool {
        let mut frames = FxHashMap::default();
        for scope in self.projected_scopes.values() {
            frames.extend(scope.container_rects.iter().map(|(&id, &rect)| (id, rect)));
        }
        let mut next = FxHashMap::default();
        for (&id, &rect) in &frames {
            if !self.nodes.get(&id).is_some_and(|n| n.is_container) {
                continue;
            }
            let member_rect = |child: NodeId, node: &super::InternalNode| {
                if let Some(&projected) = frames.get(&child)
                    && node.is_container
                    && projected.is_positive_finite()
                {
                    if self.collapsed_containers.contains(&child) {
                        self.folded_rect(child, projected)
                    } else {
                        projected
                    }
                } else {
                    node.rect
                }
            };
            let children = self.container_children(id);
            let padding = if !children.is_empty() {
                children
                    .iter()
                    .filter_map(|&child| {
                        let node = self.nodes.get(&child)?;
                        node.effectively_visible.then(|| member_rect(child, node))
                    })
                    .map(|member| {
                        (member.left() - rect.left())
                            .min(member.top() - rect.top())
                            .min(rect.right() - member.right())
                            .min(rect.bottom() - member.bottom())
                    })
                    .reduce(f32::min)
            } else {
                self.nodes
                    .iter()
                    .filter(|(_, n)| n.container == Some(id) && n.effectively_visible)
                    .map(|(&child, n)| {
                        let member = member_rect(child, n);
                        (member.left() - rect.left())
                            .min(member.top() - rect.top())
                            .min(rect.right() - member.right())
                            .min(rect.bottom() - member.bottom())
                    })
                    .reduce(f32::min)
            }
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
    ) -> (Vec<(NodeId, CanvasPoint, CanvasPoint)>, bool) {
        let was_scope = self.projected_scopes.contains_key(&scope_root);
        let rev = self.scene_rev();
        if replace_scope {
            self.projected_scopes.remove(&scope_root);
        }
        let new_rects: FxHashMap<_, _> = container_rects
            .into_iter()
            .filter(|(id, rect)| {
                self.nodes.get(id).is_some_and(|n| n.is_container) && rect.is_positive_finite()
            })
            .collect();
        if self.nodes.contains_key(&scope_root) && !new_rects.is_empty() {
            self.projected_scopes
                .entry(scope_root)
                .or_default()
                .container_rects
                .extend(new_rects);
        }
        // Apply container rect changes BEFORE stamping derived routes so routes incident to
        // projected containers are stamped against their updated resting bounds.
        let rect_changes = self.recompute_effective_container_rects();
        if self.nodes.contains_key(&scope_root) {
            let stamped_routes: Vec<_> = derived_routes
                .into_iter()
                .filter_map(|route| self.stamp_derived_route(source, route, Some(scope_root)))
                .collect();
            if !stamped_routes.is_empty() {
                let layer = self.projected_scopes.entry(scope_root).or_default();
                for (edge, route) in stamped_routes {
                    layer.derived_routes.insert(edge, route);
                }
            }
        }
        self.projected_scopes
            .retain(|_, s| !s.container_rects.is_empty() || !s.derived_routes.is_empty());
        if !self.is_projected_view() {
            // The policy switch rebuilds hulls and validates routes after restoring positions.
            return (rect_changes, false);
        }
        let mut extras_changed = self.recompute_projected_hulls_from_scopes();
        extras_changed |= self.recompute_effective_derived_routes();
        if was_scope != self.projected_scopes.contains_key(&scope_root) {
            self.invalidate_projection_membership();
        }
        (rect_changes, extras_changed || self.scene_rev() != rev)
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
        let mut pending = FxHashMap::default();
        for &id in self.container_children.keys() {
            if self.is_node_effectively_visible(id) && !self.is_container_collapsed(id) {
                pending.insert(id, 0usize);
            }
        }
        let mut leaves = Vec::new();
        for &id in self.container_children.keys() {
            if pending.contains_key(&id) {
                let count = self.container_children[&id]
                    .iter()
                    .filter(|c| pending.contains_key(*c))
                    .count();
                pending.insert(id, count);
                if count == 0 {
                    leaves.push(id);
                }
            }
        }
        // Cyclic memberships never become leaves.
        while let Some(id) = leaves.pop() {
            let children = &self.container_children[&id];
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
                result.insert(id, rect);
            }
            if let Some(parent) = self.nodes[&id].container
                && let Some(count) = pending.get_mut(&parent)
            {
                *count -= 1;
                if *count == 0 {
                    leaves.push(parent);
                }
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
    /// In document mode, hosts without explicit layouts see the current fold compaction.
    #[must_use]
    pub fn view_layout_overrides(
        &self,
    ) -> &std::collections::BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>> {
        if !self.is_projected_view() && self.view_layout_overrides.is_empty() {
            return &self.fold_compaction;
        }
        self.explicit_layouts()
    }

    pub(crate) fn explicit_layouts(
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
            .get(&id)
            .and_then(|roots| roots.last_key_value())
            .map(|(_, pos)| *pos)
            .or_else(|| self.compacted_positions.get(&id).copied())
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

    pub(super) fn bump_coordinate_lock_rev(&mut self) {
        self.coordinate_lock_rev = self.coordinate_lock_rev.saturating_add(1);
    }

    /// Ephemeral displacement, below host projections and independent of coordinate locks.
    #[must_use]
    pub fn fold_compaction_overrides(
        &self,
    ) -> &std::collections::BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>> {
        &self.fold_compaction
    }

    pub(crate) fn replace_fold_compaction(
        &mut self,
        mut layouts: std::collections::BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>>,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        layouts.retain(|&root, map| self.validate_layout(root, map));
        let mut ids: FxHashSet<_> = self.compacted_positions.drain().map(|(id, _)| id).collect();
        for map in layouts.values() {
            self.compacted_positions.extend(map);
        }
        ids.extend(self.compacted_positions.keys().copied());
        self.fold_compaction = layouts;
        self.refresh_resting(ids)
    }

    // Even an override equal to the authored geometry changes gesture eligibility.
    fn invalidate_projection_membership(&mut self) -> bool {
        self.bump_coordinate_lock_rev();
        if self.layout_coordinate_policy != crate::LayoutCoordinatePolicy::ProjectedNodesOnly {
            return false;
        }
        self.advance_scene_rev();
        true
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
            let map_is_empty = map.is_empty();
            let old_len = ids.len();
            if self.index_resting(root, &mut map, &mut ids) {
                self.view_layout_overrides.insert(root, map);
            }
            if old_len != ids.len()
                || self
                    .view_layout_overrides
                    .get(&root)
                    .map_or(0, FxHashMap::len)
                    != old_len
            {
                extra_changed |= self.invalidate_projection_membership();
            }
            if map_is_empty
                && !self.is_projected_view()
                && let Some(removed) = self.fold_compaction.remove(&root)
            {
                ids.extend(removed.keys().copied());
                self.compacted_positions
                    .retain(|id, _| !removed.contains_key(id));
                // A lower-priority root may still supply a position for the same node.
                for positions in self.fold_compaction.values() {
                    self.compacted_positions.extend(positions);
                }
            }
        } else {
            ids.extend(self.resting_roots.drain().map(|(id, _)| id));
            self.view_layout_overrides.clear();
            self.clear_document_compaction(&mut ids);
            ids.extend(
                self.manual_container_rect_overrides
                    .drain()
                    .map(|(id, _)| id),
            );
            ids.extend(self.container_rect_overrides.drain().map(|(id, _)| id));
            if !ids.is_empty() || !self.projected_scopes.is_empty() {
                extra_changed |= self.invalidate_projection_membership();
            }
            self.projected_scopes.clear();
            extra_changed |= self.set_projected_hulls(FxHashMap::default());
            extra_changed |= self.recompute_effective_derived_routes();
        }
        let changes = self.refresh_resting(ids);
        (changes, extra_changed)
    }

    fn clear_document_compaction(&mut self, ids: &mut FxHashSet<NodeId>) {
        if !self.is_projected_view() {
            self.fold_compaction.clear();
            ids.extend(self.compacted_positions.drain().map(|(id, _)| id));
        }
    }

    fn index_resting(
        &mut self,
        root: NodeId,
        map: &mut FxHashMap<NodeId, CanvasPoint>,
        ids: &mut FxHashSet<NodeId>,
    ) -> bool {
        if !self.validate_layout(root, map) {
            return false;
        }
        self.index_validated_positions(root, map, ids);
        true
    }

    fn validate_layout(&self, root: NodeId, map: &mut FxHashMap<NodeId, CanvasPoint>) -> bool {
        if !self.nodes.contains_key(&root) {
            return false;
        }
        map.retain(|id, p| {
            self.nodes.get(id).is_some_and(|node| {
                rect_at(*p, node.origin, node.expanded_rect.size).is_positive_finite()
            })
        });
        !map.is_empty()
    }

    fn index_validated_positions(
        &mut self,
        root: NodeId,
        map: &FxHashMap<NodeId, CanvasPoint>,
        ids: &mut FxHashSet<NodeId>,
    ) {
        for (&id, &pos) in map {
            self.resting_roots.entry(id).or_default().insert(root, pos);
            ids.insert(id);
        }
    }

    pub(crate) fn replace_all_resting(
        &mut self,
        mut layouts: std::collections::BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>>,
    ) -> Vec<(NodeId, CanvasPoint, CanvasPoint)> {
        let mut ids = self.resting_roots.drain().map(|(id, _)| id).collect();
        self.clear_document_compaction(&mut ids);
        layouts.retain(|&root, map| self.index_resting(root, map, &mut ids));
        if self.view_layout_overrides != layouts {
            self.invalidate_projection_membership();
        }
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
        let mut scopes_changed = false;
        if clear_all {
            affected.extend(
                self.manual_container_rect_overrides
                    .drain()
                    .map(|(id, _)| id),
            );
            affected.extend(self.container_rect_overrides.drain().map(|(id, _)| id));
            if !self.projected_scopes.is_empty() {
                self.projected_scopes.clear();
                scopes_changed = true;
            }
            self.set_projected_hulls(FxHashMap::default());
            self.rematerialize_effective_derived_routes_deferred();
        } else {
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
                let mut next = self.manual_container_rect_overrides.clone();
                if self.is_projected_view() {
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
                self.bump_coordinate_lock_rev();
                self.container_rect_overrides = next;
            }
        }
        if clear_all {
            self.resting_roots.clear();
            for map in std::mem::take(&mut self.view_layout_overrides).into_values() {
                affected.extend(map.into_keys());
            }
        }
        if !removed.is_empty() && !self.inactive_layouts.is_empty() {
            let removed: FxHashSet<_> = removed.iter().copied().collect();
            self.inactive_layouts.retain(|root, positions| {
                positions.retain(|id, _| !removed.contains(id));
                !removed.contains(root) && !positions.is_empty()
            });
        }
        for &id in removed {
            self.drag_preview_overrides.remove(&id);
            self.remove_resting_root(id, &mut affected);
            if let Some(roots) = self.resting_roots.remove(&id) {
                affected.insert(id);
                for root in roots.into_keys() {
                    if let Some(map) = self.view_layout_overrides.get_mut(&root) {
                        map.remove(&id);
                        if map.is_empty() {
                            self.view_layout_overrides.remove(&root);
                        }
                    }
                }
            }
        }
        if !affected.is_empty() || scopes_changed {
            self.bump_coordinate_lock_rev();
        }
        if !removed.is_empty() && !self.fold_compaction.is_empty() {
            affected.extend(self.compacted_positions.drain().map(|(id, _)| id));
            self.fold_compaction.retain(|root, map| {
                map.retain(|id, _| self.nodes.contains_key(id));
                self.nodes.contains_key(root) && !map.is_empty()
            });
            for map in self.fold_compaction.values() {
                self.compacted_positions.extend(map);
            }
        }
        let repositioned = self.reposition_resting(affected);
        let geometry_changed = !repositioned.is_empty();
        moved.extend(repositioned.into_iter().map(|(id, _, _)| id));
        if !clear_all && (scopes_changed || (geometry_changed && !self.projected_scopes.is_empty()))
        {
            self.recompute_projected_hulls_from_scopes();
        }
        if !clear_all && scopes_changed {
            self.rematerialize_effective_derived_routes_deferred();
        }
    }
}
