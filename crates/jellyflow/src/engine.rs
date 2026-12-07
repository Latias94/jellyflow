//! Optional ergonomic headless facade combining [`CanvasView`] and [`CanvasInputSession`].
//!
//! Adapters that prefer fine-grained borrow splitting can continue composing [`CanvasView`],
//! [`CanvasInputSession`], and [`crate::LayoutAnimator`] directly; `CanvasEngine` provides a
//! turnkey two-phase frame + command-application loop with minimal boilerplate.

use rustc_hash::FxHashMap;

use crate::{
    CanvasEvent, CanvasInputSession, CanvasPoint, CanvasView, ChangeApplyReport, ChangeBatch,
    DropIntent, EdgeAnchor, EdgeId, EdgePaintPlan, GraphChange, GraphCommandTarget, GraphPolicy,
    GraphSource, InteractionConfig, InteractionPresentation, LayoutSnapshot, NodeId,
    RenderLayoutOptions, RenderLayoutPlan, SelectionMode, SessionEffects, ViewPoint, ViewSize,
    ViewportBookmark, ViewportConstraints, ViewportTransform, ViewportTransition, zoom_viewport,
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

    #[must_use]
    pub fn reduce_motion(&self) -> bool {
        self.session.layout_animator().reduce_motion
    }

    /// Sets reduced-motion preference on the engine's layout animator and suppresses animated
    /// viewport transitions in high-level navigation helpers.
    pub fn set_reduce_motion(&mut self, reduce_motion: bool) {
        self.session.layout_animator_mut().reduce_motion = reduce_motion;
    }

    #[must_use]
    pub fn can_navigate_back(&self) -> bool {
        self.session.viewport_history().can_go_back()
    }

    #[must_use]
    pub fn can_navigate_forward(&self) -> bool {
        self.session.viewport_history().can_go_forward()
    }

    /// Navigates to `target`, recording camera history and respecting [`Self::reduce_motion`].
    pub fn navigate_to(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
    ) -> SessionEffects {
        let tr = if self.reduce_motion() {
            None
        } else {
            transition
        };
        self.session.navigate_to(&mut self.view, target, tr)
    }

    /// Navigates back in spatial camera history. Returns `false` if history is empty.
    pub fn navigate_back(&mut self, transition: Option<ViewportTransition>) -> bool {
        if !self.can_navigate_back() {
            return false;
        }
        let tr = if self.reduce_motion() {
            None
        } else {
            transition
        };
        let _ = self.session.navigate_back(&mut self.view, tr);
        true
    }

    /// Navigates forward in spatial camera history. Returns `false` if at the newest entry.
    pub fn navigate_forward(&mut self, transition: Option<ViewportTransition>) -> bool {
        if !self.can_navigate_forward() {
            return false;
        }
        let tr = if self.reduce_motion() {
            None
        } else {
            transition
        };
        let _ = self.session.navigate_forward(&mut self.view, tr);
        true
    }

    /// Captures the current camera transform and view-local focus root as a [`ViewportBookmark`].
    #[must_use]
    pub fn capture_bookmark(&self, name: impl Into<String>) -> ViewportBookmark {
        ViewportBookmark::new(name, self.view.viewport).with_focus_root(self.view.focus_root())
    }

    /// Restores a previously captured [`ViewportBookmark`] (focus root + camera transform).
    pub fn restore_bookmark<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        bookmark: &ViewportBookmark,
        transition: Option<ViewportTransition>,
    ) {
        let _ = self.view.set_focus_root(source, bookmark.focus_root);
        let _ = self.navigate_to(bookmark.viewport, transition);
    }

    /// Fits all visible graph content inside `viewport_size` with `padding_px`, recording camera
    /// history and optionally animating.
    pub fn fit_view<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        if !viewport_size.is_positive_finite() {
            return false;
        }
        self.sync(source);
        let cfg = self.session.controller().config;
        let prev = self.view.viewport;
        if !self.view.fit_view(
            source,
            viewport_size,
            padding_px,
            cfg.min_zoom,
            cfg.max_zoom,
            false,
        ) {
            return false;
        }
        let target = self.view.viewport;
        self.view.viewport = prev;
        let _ = self.navigate_to(target, transition);
        true
    }

    /// Centers `world` at the center of `viewport_size` at `zoom` (clamped to config limits).
    pub fn center_on(
        &mut self,
        viewport_size: ViewSize,
        world: CanvasPoint,
        zoom: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        if !viewport_size.is_positive_finite()
            || !world.is_finite()
            || !zoom.is_finite()
            || zoom <= 0.0
        {
            return false;
        }
        let cfg = self.session.controller().config;
        let zoom = zoom.clamp(cfg.min_zoom, cfg.max_zoom);
        let pan = CanvasPoint::new(
            viewport_size.width * 0.5 / zoom - world.x,
            viewport_size.height * 0.5 / zoom - world.y,
        );
        let Some(target) = ViewportTransform::new(pan, zoom) else {
            return false;
        };
        let _ = self.navigate_to(target, transition);
        true
    }

    /// Zooms around the center of `viewport_size` by `factor` (clamped to config limits).
    pub fn zoom_by(
        &mut self,
        viewport_size: ViewSize,
        factor: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        if !viewport_size.is_positive_finite() || !factor.is_finite() || factor <= 0.0 {
            return false;
        }
        let center = ViewPoint::new(viewport_size.width * 0.5, viewport_size.height * 0.5);
        let cfg = self.session.controller().config;
        let current = self.view.viewport;
        let next_zoom = (current.zoom * factor).clamp(cfg.min_zoom, cfg.max_zoom);
        let Some(target) = zoom_viewport(
            current,
            center,
            next_zoom,
            cfg.min_zoom,
            cfg.max_zoom,
            ViewportConstraints::default(),
        ) else {
            return false;
        };
        let tr = if self.reduce_motion() {
            None
        } else {
            transition
        };
        if let Some(tr) = tr {
            let _ = self.session.animate_viewport_to(&mut self.view, target, tr);
        } else {
            let _ = self.session.set_viewport(&mut self.view, target);
        }
        true
    }

    /// Sets a view-local branch fold override on `node`, pruning hover and triggering smooth
    /// spawn animations for newly revealed descendants (respecting [`Self::reduce_motion`]).
    pub fn set_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        collapsed: Option<bool>,
    ) -> bool {
        self.sync(source);
        let Some(parent) = source.node(node) else {
            return false;
        };
        let was_collapsed = self.view.is_collapsed(node);
        let target_collapsed = collapsed.unwrap_or(parent.collapsed);
        let expanding = was_collapsed && !target_collapsed;
        let mut descendants = if expanding || target_collapsed {
            self.view.descendants(node)
        } else {
            Vec::new()
        };
        if expanding {
            descendants.retain(|&id| !self.view.is_node_effectively_visible(id));
        }
        if !self.view.set_view_collapsed(source, node, collapsed) {
            return false;
        }
        self.session
            .controller_mut()
            .prune_hover(source, &self.view);

        let animator = self.session.layout_animator_mut();
        if expanding {
            let anchor = animator.visual_pos(node, parent.pos);
            let revealed = descendants
                .into_iter()
                .filter(|&id| self.view.is_node_effectively_visible(id))
                .filter_map(|id| source.node(id).map(|n| (id, n.pos)));
            animator.animate_spawn_from(anchor, revealed);
        } else {
            for id in descendants {
                if !self.view.is_node_effectively_visible(id) {
                    animator.cancel_node(id);
                }
            }
        }
        true
    }

    /// Toggles the view-local collapsed state of `node` with smooth unfold spawn animation.
    pub fn toggle_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
    ) -> bool {
        self.sync(source);
        let collapsed = self.view.is_collapsed(node);
        self.set_view_collapsed(source, node, Some(!collapsed))
    }

    /// Sets or clears the view-local focus root (branch hoist).
    pub fn set_focus_root<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: Option<NodeId>,
    ) -> bool {
        self.sync(source);
        self.view.set_focus_root(source, root)
    }

    /// Replaces the current selection with `node` (or clears selection when `None`).
    pub fn select_node<S: GraphSource + ?Sized>(&mut self, source: &S, node: Option<NodeId>) {
        self.sync(source);
        if let Some(id) = node {
            self.view.selection.select_node(id, SelectionMode::Replace);
        } else {
            self.view.selection.clear();
        }
    }

    /// Applies any emitted `ChangeBatch` in `effects` to `target` and immediately resynchronizes
    /// the view cache. Returns `Some(report)` when a non-empty batch was submitted.
    pub fn apply_effects<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        effects: &SessionEffects,
    ) -> Option<ChangeApplyReport> {
        self.apply_effects_with_splice(
            target,
            effects,
            None::<fn(&T, EdgeId, NodeId) -> Option<(EdgeAnchor, EdgeAnchor)>>,
        )
    }

    /// Applies `effects.batch` to `target`, optionally merging any committed single-node
    /// [`DropIntent::SpliceEdge`] into the exact same atomic [`ChangeBatch`] / Undo step.
    pub fn apply_effects_with_splice<T, F>(
        &mut self,
        target: &mut T,
        effects: &SessionEffects,
        mut splice_resolver: Option<F>,
    ) -> Option<ChangeApplyReport>
    where
        T: GraphCommandTarget + ?Sized,
        F: FnMut(&T, EdgeId, NodeId) -> Option<(EdgeAnchor, EdgeAnchor)>,
    {
        let mut batch: ChangeBatch = effects.batch.clone();
        if let Some(resolver) = splice_resolver.as_mut() {
            for ev in &effects.events {
                if let CanvasEvent::DropCommitted {
                    preview,
                    dragged_nodes,
                    external_payload_id: None,
                } = ev
                    && let DropIntent::SpliceEdge { edge, .. } = preview.intent
                    && dragged_nodes.len() == 1
                    && let Some((in_anchor, out_anchor)) = resolver(target, edge, dragged_nodes[0])
                {
                    batch.changes.push(GraphChange::SpliceNodeOntoEdge {
                        edge,
                        node: dragged_nodes[0],
                        in_anchor,
                        out_anchor,
                    });
                }
            }
        }
        if batch.is_empty() {
            return None;
        }
        let report = target.apply_change_batch(&batch);
        self.sync(target);
        Some(report)
    }

    /// Dissolves `node` in one atomic Undo step and resynchronizes the view cache.
    pub fn dissolve_node<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        node: NodeId,
    ) -> bool {
        let batch = ChangeBatch::new(vec![GraphChange::DissolveNode { node }], None);
        let applied = target.apply_change_batch(&batch).applied;
        if applied {
            self.sync(target);
        }
        applied
    }

    /// Mutes or unmutes `nodes` in one atomic Undo step and resynchronizes the view cache.
    pub fn set_nodes_muted<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        nodes: Vec<NodeId>,
        muted: bool,
    ) -> bool {
        let batch = ChangeBatch::new(vec![GraphChange::SetNodesMuted { nodes, muted }], None);
        let applied = target.apply_change_batch(&batch).applied;
        if applied {
            self.sync(target);
        }
        applied
    }

    /// Locks or unlocks `nodes` in one atomic Undo step and resynchronizes the view cache.
    pub fn set_nodes_locked<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        nodes: Vec<NodeId>,
        locked: bool,
    ) -> bool {
        let batch = ChangeBatch::new(vec![GraphChange::SetNodesLocked { nodes, locked }], None);
        let applied = target.apply_change_batch(&batch).applied;
        if applied {
            self.sync(target);
        }
        applied
    }

    /// Captures current visual node positions before a layout reflow or collapse transition.
    #[must_use]
    pub fn capture_layout_snapshot<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> FxHashMap<NodeId, CanvasPoint> {
        self.session.layout_animator().capture_positions(source)
    }

    /// Captures current visual node positions AND container/fixed-frame sizes before a layout reflow.
    #[must_use]
    pub fn capture_layout_rect_snapshot<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> LayoutSnapshot {
        self.session
            .layout_animator()
            .capture_snapshot(source, Some(&self.view))
    }

    /// Starts smooth layout motion from `before` positions to the current positions in `source`.
    pub fn animate_layout_from<S: GraphSource + ?Sized>(
        &mut self,
        before: &FxHashMap<NodeId, CanvasPoint>,
        source: &S,
    ) -> bool {
        self.session
            .layout_animator_mut()
            .animate_from_snapshot(before, source)
    }

    /// Starts smooth layout motion for BOTH node positions and container/frame sizes relative to `before`.
    pub fn animate_layout_from_rect_snapshot<S: GraphSource + ?Sized>(
        &mut self,
        before: &LayoutSnapshot,
        source: &S,
    ) -> bool {
        self.session
            .layout_animator_mut()
            .animate_from_layout_snapshot(before, source)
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
