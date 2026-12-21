use super::{CanvasEngine, CanvasPoint, FxHashMap, NodeId};
use crate::AnimationSource;

impl CanvasEngine {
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
        map: FxHashMap<NodeId, CanvasPoint>,
        animate: bool,
    ) -> bool {
        self.update_resting(Some(root), map, animate)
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
    pub fn replace_all_resting_overrides(
        &mut self,
        layouts: std::collections::BTreeMap<NodeId, FxHashMap<NodeId, CanvasPoint>>,
        animate: bool,
    ) -> bool {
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
        mut map: FxHashMap<NodeId, CanvasPoint>,
        animate: bool,
    ) -> bool {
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
