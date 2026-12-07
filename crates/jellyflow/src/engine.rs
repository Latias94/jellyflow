//! Optional ergonomic headless facade combining [`CanvasView`] and [`CanvasInputSession`].
//!
//! Adapters that prefer fine-grained borrow splitting can continue composing [`CanvasView`],
//! [`CanvasInputSession`], and [`crate::LayoutAnimator`] directly; `CanvasEngine` provides a
//! turnkey two-phase frame + command-application loop with minimal boilerplate.

use rustc_hash::FxHashMap;

use crate::{
    CanvasInputSession, CanvasPoint, CanvasView, ChangeApplyReport, EdgePaintPlan,
    GraphCommandTarget, GraphPolicy, GraphSource, InteractionConfig, InteractionPresentation,
    NodeId, RenderLayoutOptions, RenderLayoutPlan, SessionEffects, ViewSize,
};

/// Ergonomic headless canvas coordinator wrapping [`CanvasView`] + [`CanvasInputSession`].
#[derive(Debug, Clone, Default)]
pub struct CanvasEngine {
    pub view: CanvasView,
    pub session: CanvasInputSession,
}

impl CanvasEngine {
    #[must_use]
    pub fn new(config: InteractionConfig) -> Self {
        Self {
            view: CanvasView::new(),
            session: CanvasInputSession::new(config),
        }
    }

    /// Synchronizes the view cache with `source` (`O(1)` no-op when spatial revisions match) and
    /// prunes stale hover targets.
    pub fn sync<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.view.sync_graph(source);
        self.session
            .controller_mut()
            .prune_hover(source, &self.view);
    }

    /// Applies any emitted `ChangeBatch` in `effects` to `target` and immediately resynchronizes
    /// the view cache. Returns `Some(report)` when a non-empty batch was submitted.
    pub fn apply_effects<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        effects: &SessionEffects,
    ) -> Option<ChangeApplyReport> {
        if effects.batch.is_empty() {
            return None;
        }
        let report = target.apply_change_batch(&effects.batch);
        self.sync(target);
        Some(report)
    }

    /// Captures current visual node positions before a layout reflow or collapse transition.
    #[must_use]
    pub fn capture_layout_snapshot<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> FxHashMap<NodeId, CanvasPoint> {
        self.session.layout_animator().capture_positions(source)
    }

    /// Starts smooth layout motion from `before` to the current positions in `source` (respecting
    /// `reduce_motion`).
    pub fn animate_layout_from<S: GraphSource + ?Sized>(
        &mut self,
        before: &FxHashMap<NodeId, CanvasPoint>,
        source: &S,
    ) -> bool {
        self.session
            .layout_animator_mut()
            .animate_from_snapshot(before, source)
    }

    /// Phase A convenience: syncs `source`, computes merged interaction + layout-animation
    /// [`InteractionPresentation`], and builds [`RenderLayoutPlan`].
    pub fn plan_frame<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        policy: &GraphPolicy,
        options: RenderLayoutOptions,
    ) -> (InteractionPresentation, RenderLayoutPlan) {
        self.sync(source);
        let presentation = self.session.presentation(source, &self.view);
        let plan = self
            .view
            .build_render_layout_plan(source, &presentation, policy, options);
        (presentation, plan)
    }

    /// Phase B convenience: resolves [`EdgePaintPlan`] from post-flush geometry using the same
    /// frame's [`InteractionPresentation`].
    pub fn plan_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        presentation: &InteractionPresentation,
    ) -> EdgePaintPlan {
        self.view
            .build_edge_paint_plan(source, viewport_size, presentation)
    }

    /// Phase B fast path: reuses [`RenderLayoutPlan::visible_edges`] computed in Phase A on the
    /// same frame when viewport transform, viewport dimensions, and view edge-route revision all
    /// still match; otherwise falls back automatically to a full spatial query.
    pub fn plan_edges_from_layout<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        presentation: &InteractionPresentation,
        layout_plan: &RenderLayoutPlan,
    ) -> EdgePaintPlan {
        self.view.refresh_dirty_routes(source);
        if viewport_size.is_positive_finite()
            && layout_plan.viewport == self.view.viewport
            && layout_plan.viewport_size == viewport_size
            && layout_plan.scene_rev == self.view.scene_rev()
        {
            self.view.build_edge_paint_plan_for_edges(
                source,
                presentation,
                &layout_plan.visible_edges,
            )
        } else {
            self.view
                .build_edge_paint_plan(source, viewport_size, presentation)
        }
    }
}
