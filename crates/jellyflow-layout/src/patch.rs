use crate::ViewLayoutPatch;
use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasRect, DerivedEdgeRoute, DocumentKey, EdgeId, FxHashMap,
    GraphSource, HullOptions, LayoutCoordinatePolicy, NodeId, PaneId,
};
use std::{
    collections::BTreeMap,
    sync::{LazyLock, Mutex},
};

/// The stable owner of a pane-local projection, even when the root itself is pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewLayoutScope {
    pub root: NodeId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchMode {
    Merge,
    ReplaceScope,
}

#[derive(Default)]
struct Contributions {
    rects: FxHashMap<NodeId, CanvasRect>,
    routes: FxHashMap<EdgeId, DerivedEdgeRoute>,
}

#[derive(Default)]
struct Projection {
    scopes: BTreeMap<NodeId, Contributions>,
    generated_hulls: FxHashMap<NodeId, HullOptions>,
    previous_rects: FxHashMap<NodeId, Option<CanvasRect>>,
}

// Core stores positions by root, but exposes one flat rectangle and route set per pane.
// Take ownership before calling any host code. Never hold the lock across a source query.
static PROJECTIONS: LazyLock<Mutex<FxHashMap<PaneId, (DocumentKey, Projection)>>> =
    LazyLock::new(Default::default);

impl ViewLayoutPatch {
    /// Release auxiliary scope ownership when permanently closing a pane. Empty replacements
    /// also release it automatically once the last scope has been cleared.
    pub fn forget_pane(engine: &CanvasEngine) {
        PROJECTIONS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&engine.pane_id());
    }

    /// Apply one root, preserving other roots and explicit host hull settings. As for the
    /// core resting maps, the greatest root wins when two scopes project the same member.
    pub fn apply_to<S: GraphSource + ?Sized>(
        &self,
        engine: &mut CanvasEngine,
        source: &S,
        scope: ViewLayoutScope,
        mode: PatchMode,
        animate: bool,
    ) -> CanvasEffects {
        engine.sync(source);
        let root = scope.root;
        let mut positions = if mode == PatchMode::Merge {
            engine
                .view()
                .view_layout_overrides()
                .get(&root)
                .cloned()
                .unwrap_or_default()
        } else {
            FxHashMap::default()
        };
        positions.extend(self.positions.iter().map(|(&id, &pos)| (id, pos)));
        let mut changed = engine.set_view_layout_overrides(root, positions, animate);
        let key = source.document_key();
        let pane = engine.pane_id();
        let mut projection = PROJECTIONS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&pane)
            .filter(|(document, _)| *document == key)
            .map(|(_, projection)| projection)
            .unwrap_or_default();
        let mut old_routes = Vec::new();
        if mode == PatchMode::ReplaceScope
            && let Some(old) = projection.scopes.remove(&root)
        {
            old_routes.extend(old.routes.into_keys());
        }
        if !self.container_rects.is_empty() || !self.derived_routes.is_empty() {
            let layer = projection.scopes.entry(root).or_default();
            layer
                .rects
                .extend(self.container_rects.iter().map(|(&id, &rect)| (id, rect)));
            layer
                .routes
                .extend(self.derived_routes.iter().map(|r| (r.edge, r.clone())));
        }
        changed |= projection.apply_frames(engine, source);
        if !old_routes.is_empty() || !self.derived_routes.is_empty() {
            let mut routes = FxHashMap::default();
            for layer in projection.scopes.values() {
                routes.extend(layer.routes.iter().map(|(&id, route)| (id, route)));
            }
            // A previously shadowed route may become visible when a higher root is cleared.
            let mut affected: std::collections::BTreeSet<_> = old_routes.into_iter().collect();
            affected.extend(self.derived_routes.iter().map(|r| r.edge));
            if affected.iter().any(|id| !routes.contains_key(id)) {
                // Core exposes whole-set replacement only. Do not revive a sibling route
                // that the core has already invalidated after a geometry change.
                routes
                    .retain(|id, _| affected.contains(id) || engine.has_active_derived_route(*id));
                changed |=
                    engine.replace_derived_edge_routes(source, routes.into_values().cloned());
            } else {
                changed |= engine.set_derived_edge_routes(
                    source,
                    affected
                        .into_iter()
                        .filter_map(|id| routes.get(&id).copied().cloned()),
                );
            }
        }
        if !projection.scopes.is_empty() {
            PROJECTIONS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(pane, (key, projection));
        }
        let mut effects = engine.take_pending_effects();
        effects.redraw |= changed;
        effects
    }
}

impl Projection {
    fn apply_frames<S: GraphSource + ?Sized>(
        &mut self,
        engine: &mut CanvasEngine,
        source: &S,
    ) -> bool {
        let mut frames = FxHashMap::default();
        for layer in self.scopes.values() {
            frames.extend(layer.rects.iter().map(|(&id, &rect)| (id, rect)));
        }
        if frames.is_empty() && self.generated_hulls.is_empty() && self.previous_rects.is_empty() {
            return false;
        }
        let mut changed = false;
        let projected = engine.profile().interaction.layout_coordinate_policy
            == LayoutCoordinatePolicy::ProjectedView;
        if projected || !self.previous_rects.is_empty() {
            let mut rects = engine.view().view_container_rect_overrides().clone();
            self.previous_rects.retain(|&id, prior| {
                if projected && frames.contains_key(&id) {
                    return true;
                }
                if let Some(rect) = *prior {
                    rects.insert(id, rect);
                } else {
                    rects.remove(&id);
                }
                false
            });
            if projected {
                for (&id, &rect) in &frames {
                    self.previous_rects
                        .entry(id)
                        .or_insert_with(|| rects.get(&id).copied());
                    rects.insert(id, rect);
                }
            }
            changed |= engine.set_view_container_rect_overrides(rects);
        }
        let hulls = engine.save_view_state().container_hulls;
        self.generated_hulls.retain(|&id, options| {
            if hulls.get(&id) != Some(options) {
                return false;
            }
            if frames.contains_key(&id) {
                return true;
            }
            changed |= engine.set_container_hull(id, None);
            false
        });
        for (id, rect) in frames {
            if hulls.contains_key(&id) && !self.generated_hulls.contains_key(&id) {
                continue;
            }
            let padding = engine
                .view()
                .container_children(id)
                .iter()
                .filter_map(|&child| {
                    if !engine.view().is_node_effectively_visible(child) {
                        return None;
                    }
                    let member = engine.view().node_rect(source, child)?;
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
            let options = HullOptions::new(padding, padding);
            changed |= engine.set_container_hull(id, Some(options));
            self.generated_hulls.insert(id, options);
        }
        changed
    }
}
