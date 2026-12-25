use super::{CanvasEngine, CanvasPoint, FxHashMap, NodeId};
use crate::{AnimationSource, CanvasEffects, CanvasEvent, CanvasView, GraphSource, LayoutSnapshot};

type FoldUpdate = (NodeId, Option<bool>);

impl CanvasEngine {
    pub fn set_view_container_rect_overrides(
        &mut self,
        rects: impl IntoIterator<Item = (NodeId, crate::CanvasRect)>,
    ) -> bool {
        let changed = self.view.set_view_container_rect_overrides(rects);
        if changed {
            self.drop_probe_dirty = true;
            self.invalidate_frame();
        }
        changed
    }
    pub fn auto_fit_projected_containers<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        padding: f32,
    ) -> bool {
        self.sync(source);
        let changed = self.view.fit_projected_with_header(
            source,
            padding,
            self.profile().gestures.container_drag_header_height,
        );
        if changed {
            self.drop_probe_dirty = true;
            self.invalidate_frame();
        }
        changed
    }
    /// Open branches above the requested depth and close every branch at or below it.
    /// Visible roots, including a hoisted focus root, have depth zero.
    pub fn set_view_collapsed_to_depth<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        max_depth: usize,
        animate: bool,
    ) -> CanvasEffects {
        self.sync(source);
        let branches = self.view.folds_to_depth(max_depth);
        self.apply_view_folds(source, branches, Vec::new(), animate)
    }

    /// Expand all folded branches and containers, including those outside the focus root.
    pub fn expand_all_view_folds<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        animate: bool,
    ) -> CanvasEffects {
        self.sync(source);
        let mut branches = Vec::new();
        let mut containers = Vec::new();
        for &id in self.view.draw_order() {
            if self.view.is_collapsed(id) {
                branches.push((id, Some(false)));
            }
            if self.view.is_container_collapsed(id) {
                containers.push((id, Some(false)));
            }
        }
        self.apply_view_folds(source, branches, containers, animate)
    }

    /// Restore authored branch and container folds without changing the document.
    pub fn clear_view_fold_overrides<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        animate: bool,
    ) -> CanvasEffects {
        self.sync(source);
        let mut branches = Vec::new();
        let mut containers = Vec::new();
        for &id in self.view.draw_order() {
            if self.view.fold_override(id).is_some() {
                branches.push((id, None));
            }
            if self.view.container_fold_override(id).is_some() {
                containers.push((id, None));
            }
        }
        self.apply_view_folds(source, branches, containers, animate)
    }

    fn apply_view_folds<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        branches: Vec<FoldUpdate>,
        containers: Vec<FoldUpdate>,
        animate: bool,
    ) -> CanvasEffects {
        let mut effects = CanvasEffects::default();
        if branches.is_empty() && containers.is_empty() {
            return self.finish_effects(effects);
        }
        let animate = animate && !self.is_motion_disabled();
        let selection = self.view.revisions().selection;
        let branch_states: Vec<_> = branches
            .iter()
            .map(|&(id, _)| (id, self.view.is_collapsed(id)))
            .collect();
        let container_states: Vec<_> = containers
            .iter()
            .map(|&(id, _)| (id, self.view.is_container_collapsed(id)))
            .collect();
        let before = animate.then(|| self.fold_layout_snapshot(&containers));
        let ghosts = if animate {
            self.snapshot_visible(if containers.is_empty() {
                crate::ExitGhostReason::BranchFold
            } else {
                crate::ExitGhostReason::ContainerFold
            })
        } else {
            Default::default()
        };
        if !self
            .view
            .set_combined_fold_overrides(source, branches, containers)
        {
            return self.finish_effects(effects);
        }
        for (node, was) in branch_states {
            let collapsed = self.view.is_collapsed(node);
            if was != collapsed {
                effects.events.push(CanvasEvent::NodeFoldToggled {
                    node,
                    collapsed,
                    view_local: true,
                });
            }
        }
        for (node, was) in container_states {
            let collapsed = self.view.is_container_collapsed(node);
            if was != collapsed {
                if !animate {
                    self.layout_animator.cancel_node(node);
                }
                effects
                    .events
                    .push(CanvasEvent::ContainerFoldChanged { node, collapsed });
            }
        }
        for &id in self.view.draw_order() {
            if !self.view.is_node_effectively_visible(id) {
                self.layout_animator.cancel_node(id);
                self.preview_animator.cancel_node(id);
            }
        }
        if let Some(mut before) = before {
            before
                .positions
                .retain(|&id, _| self.view.is_node_effectively_visible(id));
            before.sizes.retain(|&id, _| {
                self.view.is_node_effectively_visible(id)
                    && before.collapsed_containers.contains(&id)
                        != self.view.is_container_collapsed(id)
            });
            self.animate_synced_rects(&before, source);
        }
        self.finish_projection_with_animation(source, ghosts, animate);
        self.prune_transients(source);
        self.refresh_emphasis(source);
        if selection != self.view.revisions().selection {
            self.report_programmatic_selection(&mut effects);
        }
        self.drop_probe_dirty = true;
        effects.redraw = true;
        self.finish_effects(effects)
    }

    // Only folded containers can change size. Newly visible cards start at their
    // previous visible proxy, leaving unrelated layout springs undisturbed.
    fn fold_layout_snapshot(&self, containers: &[FoldUpdate]) -> LayoutSnapshot {
        let mut snapshot = LayoutSnapshot::default();
        for &id in self.view.draw_order() {
            if !self.view.is_node_effectively_visible(id)
                && let Some(proxy) = self.view.visible_endpoint_or_proxy(id)
                && let Some(pos) = self.drop_probe_pos(proxy)
            {
                snapshot.positions.insert(id, pos);
            }
        }
        for &(id, _) in containers {
            if let Some(rect) = self.live_node_rect(id) {
                snapshot.sizes.insert(id, rect.size);
                if self.view.is_container_collapsed(id) {
                    snapshot.collapsed_containers.insert(id);
                }
            }
        }
        snapshot
    }

    pub fn set_view_container_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
        collapsed: Option<bool>,
    ) -> bool {
        self.set_view_container_collapsed_with_animation(source, container, collapsed, true)
    }

    /// Takes events queued by view operations that return only a change flag.
    pub fn drain_pending_events(&mut self) -> Vec<CanvasEvent> {
        std::mem::take(&mut self.pending_events)
    }

    /// Overrides the container-header state for this view and animates newly visible members.
    pub fn set_view_container_collapsed_with_animation<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
        collapsed: Option<bool>,
        animate: bool,
    ) -> bool {
        self.sync(source);
        let before = self.view.is_container_collapsed(container);
        let display = self.live_node_rect(container);
        let previous = if animate {
            self.snapshot_visible(crate::ExitGhostReason::ContainerFold)
        } else {
            Default::default()
        };
        let mut members = self.view.container_descendants(container);
        if before {
            members.retain(|&id| !self.view.is_node_effectively_visible(id));
        }
        if !self
            .view
            .set_view_container_collapsed(source, container, collapsed)
        {
            return false;
        }
        let after = self.view.is_container_collapsed(container);
        if before != after {
            self.pending_events.push(CanvasEvent::ContainerFoldChanged {
                node: container,
                collapsed: after,
            });
            if animate {
                if let (Some(from), Some(to)) = (display, self.view.node_rect(source, container)) {
                    self.layout_animator.animate_fold_size(
                        container,
                        from.size,
                        to.size,
                        self.effective_motion().container_fold,
                    );
                }
                self.animate_fold(source, container, before, members);
            } else {
                self.layout_animator.cancel_node(container);
                for id in members {
                    self.layout_animator.cancel_node(id);
                }
            }
        }
        self.finish_projection_with_animation(source, previous, animate);
        self.refresh_emphasis(source);
        self.prune_transients(source);
        self.drop_probe_dirty = true;
        self.invalidate_frame();
        true
    }

    pub fn set_view_hidden_nodes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        hidden: impl IntoIterator<Item = NodeId>,
    ) -> bool {
        self.sync(source);
        let changed = self.view.set_view_hidden_nodes(source, hidden);
        self.view_projection_changed(source, changed)
    }

    pub fn set_view_node_hidden<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        hidden: bool,
    ) -> bool {
        self.sync(source);
        let changed = self.view.set_view_node_hidden(source, node, hidden);
        self.view_projection_changed(source, changed)
    }

    pub fn clear_view_hidden_nodes<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        self.set_view_hidden_nodes(source, [])
    }

    /// Overrides the folded header size for one container in this view.
    /// Pass `None` to fall back to `SceneSettings::collapsed_container_sizing`.
    pub fn set_collapsed_container_size<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
        size: Option<crate::CanvasSize>,
    ) -> bool {
        self.sync(source);
        let changed = self
            .view
            .set_collapsed_container_size(source, container, size);
        if changed
            && self.layout_animator.folding(container)
            && let (Some(from), Some(to)) = (
                self.live_node_rect(container),
                self.view.node_rect(source, container),
            )
        {
            self.layout_animator.animate_fold_size(
                container,
                from.size,
                to.size,
                self.effective_motion().container_fold,
            );
        }
        self.view_projection_changed(source, changed)
    }

    fn view_projection_changed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        changed: bool,
    ) -> bool {
        if changed {
            self.prune_transients(source);
            self.finish_projection(source, Default::default());
            self.refresh_emphasis(source);
            self.drop_probe_dirty = true;
            self.invalidate_frame();
        }
        changed
    }

    pub fn set_derived_edge_routes<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
        routes: impl IntoIterator<Item = crate::DerivedEdgeRoute>,
    ) -> bool {
        self.sync(source);
        let changed = self.view.set_derived_edge_routes(source, routes);
        self.on_derived_routes_changed(changed)
    }

    pub fn replace_derived_edge_routes<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
        routes: impl IntoIterator<Item = crate::DerivedEdgeRoute>,
    ) -> bool {
        self.sync(source);
        let changed = self.view.replace_derived_edge_routes(source, routes);
        self.on_derived_routes_changed(changed)
    }

    pub fn clear_derived_edge_routes<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
    ) -> bool {
        self.sync(source);
        let changed = self.view.clear_derived_edge_routes();
        self.on_derived_routes_changed(changed)
    }

    /// Removes derived routes for the specified edges only, leaving all other derived routes intact.
    pub fn remove_derived_edge_routes<S: crate::GraphSource + ?Sized>(
        &mut self,
        source: &S,
        edges: impl IntoIterator<Item = crate::EdgeId>,
    ) -> bool {
        self.sync(source);
        let changed = self.view.remove_derived_edge_routes(edges);
        self.on_derived_routes_changed(changed)
    }

    /// Applies one scope-layered projected view patch (positions, projected container frames,
    /// transient hulls, and scope-owned derived edge routes) owned by `scope_root`.
    ///
    /// Greatest `scope_root` wins across overlapping scopes. External derived routes and
    /// persisted host container hulls are preserved. In persistent document mode, the patch
    /// stays paused until projection resumes, leaving fold compaction untouched.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_projected_scope_patch<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        scope_root: NodeId,
        positions: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
        container_rects: impl IntoIterator<Item = (NodeId, crate::CanvasRect)>,
        derived_routes: impl IntoIterator<Item = crate::DerivedEdgeRoute>,
        replace_scope: bool,
        animate: bool,
    ) -> CanvasEffects {
        self.sync(source);
        if !self.view.is_projected_view() {
            // The active layouts and animations belong to document fold compaction.
            self.view
                .patch_inactive_layout(scope_root, positions, replace_scope);
            self.view.apply_projected_scope_extras(
                source,
                scope_root,
                container_rects,
                derived_routes,
                replace_scope,
            );
            return self.finish_effects(CanvasEffects::default());
        }
        let mut pos_map = if replace_scope {
            FxHashMap::default()
        } else {
            self.view
                .view_layout_overrides()
                .get(&scope_root)
                .cloned()
                .unwrap_or_default()
        };
        pos_map.extend(positions);
        let container_rects: Vec<_> = container_rects.into_iter().collect();
        let mut cancelled = false;
        if !animate {
            if let Some(old) = self.view.view_layout_overrides().get(&scope_root) {
                for &id in old.keys() {
                    cancelled |= self.layout_animator.cancel_node(id);
                }
            }
            for id in self.view.projected_scope_container_ids(scope_root) {
                cancelled |= self.layout_animator.cancel_node(id);
            }
            if self.view.view_resting_pos(scope_root).is_some() {
                for (&id, pos) in &pos_map {
                    if pos.is_finite() {
                        cancelled |= self.layout_animator.cancel_node(id);
                    }
                }
                for &(id, rect) in &container_rects {
                    if rect.is_positive_finite() && source.node(id).is_some_and(|n| n.is_container)
                    {
                        cancelled |= self.layout_animator.cancel_node(id);
                    }
                }
            }
        }
        let (mut changes, mut extras_changed) = self
            .view
            .replace_resting_with_flag(Some(scope_root), pos_map);
        let (extra_changes, extras) = self.view.apply_projected_scope_extras(
            source,
            scope_root,
            container_rects,
            derived_routes,
            replace_scope,
        );
        merge_resting_changes(&mut changes, extra_changes);
        extras_changed |= extras;
        let applied = self.apply_resting_changes(changes, animate);
        if !applied && (extras_changed || cancelled) {
            if cancelled {
                self.layout_generation = self.layout_generation.wrapping_add(1);
            }
            self.drop_probe_dirty = true;
            self.invalidate_frame();
        }
        let changed = applied || extras_changed || cancelled;
        self.finish_effects(CanvasEffects {
            redraw: changed,
            ..Default::default()
        })
    }

    /// Clears all projected positions, container rects, transient hulls, and derived routes
    /// owned by `scope_root`, preserving sibling scopes, external routes, and host hulls.
    pub fn clear_projected_scope<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        scope_root: NodeId,
        animate: bool,
    ) -> CanvasEffects {
        self.apply_projected_scope_patch(source, scope_root, [], [], [], true, animate)
    }

    #[must_use]
    pub fn has_active_derived_route(&self, edge: crate::EdgeId) -> bool {
        self.view.has_active_derived_route(edge)
    }

    fn on_derived_routes_changed(&mut self, changed: bool) -> bool {
        if changed {
            self.drop_probe_dirty = true;
            self.invalidate_frame();
        }
        changed
    }

    /// Cancel motions owned by a disappearing layout root, including surviving children.
    pub(super) fn prune_layout_roots<S: crate::GraphSource + ?Sized>(&mut self, source: &S) {
        if self
            .view
            .focus_root()
            .is_some_and(|id| source.node(id).is_none())
        {
            self.cancel_gesture();
            if !self.view.is_projected_view() {
                self.clear_view_layout_overrides(None, false);
                if self.layout_animator.is_active() {
                    self.layout_animator.clear();
                    self.layout_generation = self.layout_generation.wrapping_add(1);
                }
                return;
            }
        }
        if self.layout_animator.is_active() {
            let missing: Vec<_> = self
                .view
                .view_layout_overrides()
                .keys()
                .copied()
                .filter(|&root| source.node(root).is_none())
                .collect();
            for root in missing {
                self.clear_view_layout_overrides(Some(root), false);
            }
        }
    }

    /// Installs a view-local layout without changing the document or canonical sizes.
    pub fn set_view_layout_overrides(
        &mut self,
        root: NodeId,
        map: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
        animate: bool,
    ) -> bool {
        self.update_resting(Some(root), map.into_iter().collect(), animate)
    }

    pub fn clear_view_layout_overrides(&mut self, root: Option<NodeId>, animate: bool) -> bool {
        self.update_resting(root, FxHashMap::default(), animate)
    }

    fn update_resting(
        &mut self,
        root: Option<NodeId>,
        map: FxHashMap<NodeId, CanvasPoint>,
        animate: bool,
    ) -> bool {
        let mut cancelled = false;
        if !animate {
            match root {
                Some(r) => {
                    if let Some(old) = self.view.view_layout_overrides().get(&r) {
                        for &id in old.keys() {
                            cancelled |= self.layout_animator.cancel_node(id);
                        }
                    }
                    if self.view.view_resting_pos(r).is_some() {
                        for (&id, pos) in &map {
                            if pos.is_finite() {
                                cancelled |= self.layout_animator.cancel_node(id);
                            }
                        }
                    }
                }
                None => {
                    for old in self.view.view_layout_overrides().values() {
                        for &id in old.keys() {
                            cancelled |= self.layout_animator.cancel_node(id);
                        }
                    }
                }
            }
        }
        let (changes, extra_changed) = self.view.replace_resting_with_flag(root, map);
        let applied = self.apply_resting_changes(changes, animate);
        if !applied && (extra_changed || cancelled) {
            if cancelled {
                self.layout_generation = self.layout_generation.wrapping_add(1);
            }
            self.drop_probe_dirty = true;
            self.invalidate_frame();
            return true;
        }
        applied
    }

    /// Replace only transient fold displacement. Host projections retain priority.
    pub fn replace_fold_compaction_overrides(
        &mut self,
        layouts: std::collections::BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>>,
        animate: bool,
    ) -> bool {
        let mut cancelled = false;
        if !animate {
            for id in self
                .view
                .fold_compaction_overrides()
                .values()
                .chain(layouts.values())
                .flat_map(|map| map.keys())
            {
                if !self.view.is_node_projected(*id) {
                    cancelled |= self.layout_animator.cancel_node(*id);
                }
            }
        }
        let changes = self.view.replace_fold_compaction(layouts);
        if !self.apply_resting_changes(changes, animate) {
            if !cancelled {
                return false;
            }
            self.layout_generation = self.layout_generation.wrapping_add(1);
            self.drop_probe_dirty = true;
            self.invalidate_frame();
        }
        true
    }

    /// Replace the complete view-local layout in one pass. Nodes shared by
    /// multiple roots move directly to their final position.
    pub fn replace_all_resting_overrides<M: IntoIterator<Item = (NodeId, CanvasPoint)>>(
        &mut self,
        layouts: impl IntoIterator<Item = (NodeId, M)>,
        animate: bool,
    ) -> bool {
        let layouts = CanvasView::collect_layouts(layouts);
        let mut cancelled = false;
        if !animate {
            for map in self.view.view_layout_overrides().values() {
                for &id in map.keys() {
                    cancelled |= self.layout_animator.cancel_node(id);
                }
            }
            for map in layouts.values() {
                for &id in map.keys() {
                    cancelled |= self.layout_animator.cancel_node(id);
                }
            }
        }
        let rev = self.view.scene_rev();
        let changes = self.view.replace_all_resting(layouts);
        let applied = self.apply_resting_changes(changes, animate);
        if !applied && (cancelled || rev != self.view.scene_rev()) {
            self.layout_generation = self.layout_generation.wrapping_add(1);
            self.drop_probe_dirty = true;
            self.invalidate_frame();
            return true;
        }
        applied
    }

    pub(super) fn apply_resting_changes(
        &mut self,
        changes: Vec<(NodeId, CanvasPoint, CanvasPoint)>,
        animate: bool,
    ) -> bool {
        if changes.is_empty() {
            return false;
        }
        for (id, from, to) in changes {
            if animate {
                self.layout_animator.animate_node(id, from, to);
            } else {
                self.layout_animator.cancel_node(id);
            }
        }
        self.layout_generation = self.layout_generation.wrapping_add(1);
        self.drop_probe_dirty = true;
        self.invalidate_frame();
        true
    }

    /// Position used by drop arbitration, independent of ghost slots and pointer translation.
    #[must_use]
    pub fn drop_probe_pos(&self, id: NodeId) -> Option<CanvasPoint> {
        Some(
            self.layout_animator
                .visual_pos(id, self.view.view_resting_pos(id)?),
        )
    }

    #[must_use]
    pub fn presented_pos(&self, id: NodeId) -> Option<CanvasPoint> {
        if let Some(delta) = self.controller.drag_delta_for(id) {
            return Some(self.view.view_resting_pos(id)? + delta);
        }
        Some(
            self.preview_animator.visual_pos(
                id,
                self.view
                    .drag_preview_overrides
                    .get(&id)
                    .copied()
                    .unwrap_or(self.drop_probe_pos(id)?),
            ),
        )
    }

    /// Keep preview motion separate so a layout spring on the same node continues to drive probing.
    pub fn set_drag_preview_overrides(
        &mut self,
        map: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
        animate: bool,
    ) -> bool {
        let mut map: FxHashMap<_, _> = map.into_iter().collect();
        map.retain(|&id, p| p.is_finite() && self.view.is_node_effectively_visible(id));
        let changed = map != self.view.drag_preview_overrides
            || (!animate && self.preview_animator.is_active());
        if !changed {
            return false;
        }
        if animate {
            let ids: rustc_hash::FxHashSet<_> = map
                .keys()
                .chain(self.view.drag_preview_overrides.keys())
                .copied()
                .collect();
            for id in ids {
                if let (Some(from), Some(rest)) = (self.presented_pos(id), self.drop_probe_pos(id))
                {
                    self.preview_animator.animate_node_with_source(
                        id,
                        from,
                        map.get(&id).copied().unwrap_or(rest),
                        AnimationSource::DragPreview,
                    );
                }
            }
        } else {
            self.preview_animator
                .cancel_source(AnimationSource::DragPreview);
        }
        self.view.drag_preview_overrides = map;
        // Probe against the last measured layout while speculative cards reflow.
        self.view.advance_scene_rev();
        self.invalidate_frame();
        true
    }

    pub fn clear_drag_preview_overrides(&mut self, animate: bool) -> bool {
        self.set_drag_preview_overrides(FxHashMap::default(), animate)
    }
}

fn merge_resting_changes(
    base: &mut Vec<(NodeId, CanvasPoint, CanvasPoint)>,
    next: Vec<(NodeId, CanvasPoint, CanvasPoint)>,
) {
    if next.is_empty() {
        return;
    }
    if base.is_empty() {
        *base = next;
        return;
    }
    let mut by_node: FxHashMap<NodeId, usize> = base
        .iter()
        .enumerate()
        .map(|(idx, &(id, _, _))| (id, idx))
        .collect();
    for (id, from, to) in next {
        if let Some(&idx) = by_node.get(&id) {
            base[idx].2 = to;
        } else {
            by_node.insert(id, base.len());
            base.push((id, from, to));
        }
    }
}
