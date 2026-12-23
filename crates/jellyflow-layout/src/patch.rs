use crate::ViewLayoutPatch;
use jellyflow::{CanvasEffects, CanvasEngine, GraphSource, NodeId};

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

impl ViewLayoutPatch {
    /// Apply one root, preserving other roots, external derived routes, and explicit host hull
    /// settings. As for the core resting maps, the greatest root wins when two scopes project the
    /// same member.
    pub fn apply_to<S: GraphSource + ?Sized>(
        &self,
        engine: &mut CanvasEngine,
        source: &S,
        scope: ViewLayoutScope,
        mode: PatchMode,
        animate: bool,
    ) -> CanvasEffects {
        if mode == PatchMode::ReplaceScope
            && self.positions.is_empty()
            && self.container_rects.is_empty()
            && self.derived_routes.is_empty()
        {
            return engine.clear_projected_scope(source, scope.root, animate);
        }
        engine.apply_projected_scope_patch(
            source,
            scope.root,
            self.positions.iter().map(|(&id, &pos)| (id, pos)),
            self.container_rects.iter().map(|(&id, &rect)| (id, rect)),
            self.derived_routes.iter().cloned(),
            mode == PatchMode::ReplaceScope,
            animate,
        )
    }
}
