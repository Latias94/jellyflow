use super::{CanvasEngine, CanvasPoint, FxHashMap, NodeId};
use crate::{AnimationSource, CanvasEvent, CanvasView, GraphSource};

impl CanvasEngine {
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
            self.clear_view_layout_overrides(None, false);
            self.layout_animator.clear();
        } else if self.layout_animator.is_active() {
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
        let changes = self.view.replace_resting(root, map);
        self.apply_resting_changes(changes, animate)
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
        let changes = self.view.replace_all_resting(layouts);
        let applied = self.apply_resting_changes(changes, animate);
        if !applied && cancelled {
            self.drop_probe_dirty = true;
            self.invalidate_frame();
            return true;
        }
        applied
    }

    fn apply_resting_changes(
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
