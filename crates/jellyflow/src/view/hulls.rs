use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use super::{CanvasView, LiveNodeRects};
use crate::{
    CanvasRect, HierarchicalSpatialIndex, HullOptions, NodeId, RoundedHull,
    compute_rounded_hull_with_scratch,
};

#[derive(serde::Serialize, serde::Deserialize)]
struct HullSettings {
    padding: f32,
    corner_radius: f32,
}

impl serde::Serialize for HullOptions {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        HullSettings {
            padding: self.padding,
            corner_radius: self.corner_radius,
        }
        .serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for HullOptions {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = HullSettings::deserialize(deserializer)?;
        Ok(Self::new(value.padding, value.corner_radius))
    }
}

type HullMap = FxHashMap<NodeId, Arc<RoundedHull>>;

#[derive(Debug, Default, Clone)]
pub(super) struct HullCache {
    pub(super) options: FxHashMap<NodeId, HullOptions>,
    pub(super) projected_options: FxHashMap<NodeId, HullOptions>,
    pub(super) index: HierarchicalSpatialIndex<NodeId>,
    resting: Arc<HullMap>,
    dirty: FxHashSet<NodeId>,
    pub(super) motion: crate::spatial::SharedScratch<(LiveNodeRects, FrameHulls)>,
}

impl HullCache {
    pub(super) fn has_any(&self, projected_active: bool) -> bool {
        !self.options.is_empty() || (projected_active && !self.projected_options.is_empty())
    }

    pub(super) fn effective_options(
        &self,
        id: NodeId,
        projected_active: bool,
    ) -> Option<HullOptions> {
        self.options.get(&id).copied().or_else(|| {
            projected_active
                .then(|| self.projected_options.get(&id).copied())
                .flatten()
        })
    }

    pub(super) fn is_projected_only(&self, id: NodeId, projected_active: bool) -> bool {
        projected_active
            && !self.options.contains_key(&id)
            && self.projected_options.contains_key(&id)
    }

    pub(super) fn mark(&mut self, owner: Option<NodeId>) {
        if let Some(id) = owner
            && (self.options.contains_key(&id) || self.projected_options.contains_key(&id))
        {
            self.dirty.insert(id);
        }
    }

    pub(super) fn remove(&mut self, id: NodeId) {
        let removed_host = self.options.remove(&id).is_some();
        let removed_projected = self.projected_options.remove(&id).is_some();
        if removed_host || removed_projected {
            self.index.remove(id);
            Arc::make_mut(&mut self.resting).remove(&id);
            self.dirty.remove(&id);
        }
    }

    pub(super) fn clear_host(&mut self) {
        self.dirty.extend(self.options.drain().map(|(id, _)| id));
    }
}

/// A frame shares resting hulls and replaces only groups with moving members.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct FrameHulls {
    resting: Option<Arc<HullMap>>,
    moving: FxHashMap<NodeId, Option<RoundedHull>>,
}

impl FrameHulls {
    pub(crate) fn clear(&mut self) {
        self.resting = None;
        self.moving.clear();
    }
    pub(super) fn resting_release(&mut self) {
        self.resting = None;
    }
    pub(crate) fn get(&self, id: NodeId) -> Option<&RoundedHull> {
        match self.moving.get(&id) {
            Some(hull) => hull.as_ref(),
            None => self.resting.as_ref()?.get(&id).map(Arc::as_ref),
        }
    }
}

impl CanvasView {
    pub(super) fn shares_resting_hulls(&self, frame: &FrameHulls) -> bool {
        frame
            .resting
            .as_ref()
            .is_some_and(|map| Arc::ptr_eq(map, &self.hulls.resting))
    }

    /// Enables a view-local outline derived solely from explicit container membership.
    pub fn set_container_hull(&mut self, container: NodeId, options: Option<HullOptions>) -> bool {
        if let Some(options) = options {
            let Some(options) = options.clamped() else {
                return false;
            };
            if !self.nodes.get(&container).is_some_and(|n| n.is_container)
                || self.hulls.options.get(&container) == Some(&options)
            {
                return false;
            }
            self.hulls.options.insert(container, options);
            self.hulls.mark(Some(container));
            self.refresh_hulls([]);
        } else {
            if self.hulls.options.remove(&container).is_none() {
                return false;
            }
            self.hulls.dirty.insert(container);
            self.refresh_hulls([]);
        }
        self.touch_scene();
        true
    }

    pub(super) fn set_projected_hulls(&mut self, next: FxHashMap<NodeId, HullOptions>) -> bool {
        let next: FxHashMap<_, _> = next
            .into_iter()
            .filter_map(|(id, options)| {
                let options = options.clamped()?;
                self.nodes
                    .get(&id)
                    .is_some_and(|n| n.is_container)
                    .then_some((id, options))
            })
            .collect();
        if self.hulls.projected_options == next {
            return false;
        }
        let mut affected = FxHashSet::default();
        for (&id, &old) in &self.hulls.projected_options {
            if next.get(&id) != Some(&old) {
                affected.insert(id);
            }
        }
        for (&id, &opt) in &next {
            if self.hulls.projected_options.get(&id) != Some(&opt) {
                affected.insert(id);
            }
        }
        self.hulls.projected_options = next;
        if !self.is_projected_view() {
            return false;
        }
        let mut changed = false;
        for id in affected {
            if !self.hulls.options.contains_key(&id) {
                self.hulls.dirty.insert(id);
                changed = true;
            }
        }
        if changed {
            self.refresh_hulls([]);
            self.touch_scene();
        }
        changed
    }

    pub(super) fn refresh_projected_hull_visibility(&mut self) -> bool {
        let mut changed = false;
        for &id in self.hulls.projected_options.keys() {
            if !self.hulls.options.contains_key(&id) {
                self.hulls.dirty.insert(id);
                changed = true;
            }
        }
        if changed {
            self.refresh_hulls([]);
            self.touch_scene();
        }
        changed
    }

    /// Resting geometry for detachment and membership probes.
    #[must_use]
    pub fn container_hull(&self, container: NodeId) -> Option<&RoundedHull> {
        self.hulls.resting.get(&container).map(Arc::as_ref)
    }

    fn derive_hull(&self, id: NodeId, live: Option<&LiveNodeRects>) -> Option<RoundedHull> {
        let options = self.hulls.effective_options(id, self.is_projected_view())?;
        if !self.is_node_effectively_visible(id) || self.is_container_collapsed(id) {
            return None;
        }
        self.live_scratch.with(|scratch| {
            let rects = &mut scratch.hull_rects;
            rects.clear();
            rects.extend(self.container_children(id).iter().filter_map(|member| {
                let node = self.nodes.get(member).filter(|n| n.effectively_visible)?;
                live.and_then(|nodes| nodes.get(member))
                    .copied()
                    .unwrap_or(Some(node.rect))
            }));
            if scratch.hull.hull.is_none() {
                scratch.hull.hull = scratch.recycled_hulls.pop();
            }
            compute_rounded_hull_with_scratch(
                rects,
                options.padding,
                options.corner_radius,
                &mut scratch.hull,
            )?;
            scratch.hull.hull.take()
        })
    }

    pub(crate) fn refresh_hulls(&mut self, changed: impl IntoIterator<Item = NodeId>) {
        if !self.hulls.has_any(self.is_projected_view()) && self.hulls.dirty.is_empty() {
            return;
        }
        for id in changed {
            // InternalNode::container is the reverse index of container_children.
            self.hulls
                .mark(self.nodes.get(&id).and_then(|node| node.container));
            self.hulls.mark(Some(id));
        }
        for id in std::mem::take(&mut self.hulls.dirty) {
            if let Some(hull) = self.derive_hull(id, None) {
                self.hulls.index.upsert(id, hull.bounds());
                Arc::make_mut(&mut self.hulls.resting).insert(id, Arc::new(hull));
            } else {
                self.hulls.index.remove(id);
                Arc::make_mut(&mut self.hulls.resting).remove(&id);
            }
        }
    }

    pub(crate) fn frame_hulls(&self, nodes: &LiveNodeRects) -> FrameHulls {
        let mut hulls = FrameHulls::default();
        self.frame_hulls_into(nodes, &mut hulls);
        hulls
    }
    pub(crate) fn frame_hulls_into(&self, nodes: &LiveNodeRects, hulls: &mut FrameHulls) {
        hulls.resting = Some(self.hulls.resting.clone());
        if !hulls.moving.is_empty() {
            self.live_scratch.with(|scratch| {
                scratch
                    .recycled_hulls
                    .extend(hulls.moving.drain().filter_map(|(_, hull)| hull));
            });
        }
        if self.hulls.has_any(self.is_projected_view()) {
            for member in nodes.keys() {
                if let Some(owner) = self.nodes.get(member).and_then(|node| node.container)
                    && self
                        .hulls
                        .effective_options(owner, self.is_projected_view())
                        .is_some()
                {
                    hulls
                        .moving
                        .entry(owner)
                        .or_insert_with(|| self.derive_hull(owner, Some(nodes)));
                }
            }
        }
    }

    pub(crate) fn hull_candidates(
        &self,
        query: CanvasRect,
        live: Option<&FrameHulls>,
    ) -> Vec<NodeId> {
        let mut out = Vec::new();
        self.visit_hull_candidates(query, live, |id| out.push(id));
        out
    }
    pub(crate) fn visit_hull_candidates(
        &self,
        query: CanvasRect,
        live: Option<&FrameHulls>,
        mut visit: impl FnMut(NodeId),
    ) {
        if !self.hulls.has_any(self.is_projected_view()) {
            return;
        }
        self.node_query.with(|scratch| {
            for id in self
                .hulls
                .index
                .query_rect_into_with_scratch(query, scratch)
            {
                if live.is_none_or(|live| !live.moving.contains_key(id))
                    && self
                        .container_hull(*id)
                        .is_some_and(|h| h.bounds().intersects(query))
                {
                    visit(*id)
                }
            }
        });
        if let Some(live) = live {
            live.moving
                .iter()
                .filter_map(|(&id, hull)| {
                    hull.as_ref()
                        .filter(|h| h.bounds().intersects(query))
                        .map(|_| id)
                })
                .for_each(visit);
        }
    }
}
