use jellyflow::{
    CanvasEngine, CanvasEvent, CanvasPoint, CanvasRect, ChangeOrigin, GraphCommandTarget,
    GraphSource, NodeId, NodeLod, RevealOptions, RevealPlan, RevealRestore, RevealTarget,
    ViewInsets, ViewRect, ViewSize, ViewportBookmark, ViewportTransform, ViewportTransition,
    zoom_viewport,
};

use crate::backend::*;
use crate::shared::paint::view_to_window;

use super::{FlowCanvas, FlowCanvasEvent};

impl<S: GraphCommandTarget + 'static> FlowCanvas<S> {
    #[must_use]
    pub fn viewport(&self) -> ViewportTransform {
        self.engine.borrow().viewport()
    }

    #[must_use]
    pub fn viewport_size(&self) -> ViewSize {
        let size = self.viewport_bounds.get().size;
        ViewSize::new(size.width.as_f32(), size.height.as_f32())
    }

    #[must_use]
    pub fn has_visible_nodes(&self) -> bool {
        self.engine.borrow().has_visible_nodes(self.viewport_size())
    }

    #[must_use]
    pub fn is_content_offscreen(&self) -> bool {
        self.engine
            .borrow()
            .is_content_offscreen(self.viewport_size())
    }

    /// Frames visible content, falling back to a nearby card when fit lands in empty space.
    pub fn back_to_content(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.move_camera(window, cx, |engine, source, size| {
            engine.back_to_content(
                source,
                size,
                engine.profile().camera.fit_view_padding_px,
                transition,
            )
        })
    }

    #[must_use]
    pub fn can_navigate_back(&self) -> bool {
        self.engine.borrow().can_navigate_back()
    }

    #[must_use]
    pub fn can_navigate_forward(&self) -> bool {
        self.engine.borrow().can_navigate_forward()
    }

    pub fn navigate_back(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_reduce_motion(cx);
        let effects = self.engine.borrow_mut().navigate_back(transition);
        self.apply_effects(effects, window, cx);
    }

    pub fn navigate_forward(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_reduce_motion(cx);
        let effects = self.engine.borrow_mut().navigate_forward(transition);
        self.apply_effects(effects, window, cx);
    }

    pub fn save_bookmark(&mut self, name: impl Into<String>, cx: &mut Context<Self>) {
        self.sync_document(cx);
        self.engine.borrow_mut().sync(self.source.read(cx));
        let name = name.into();
        self.bookmarks
            .insert(name.clone(), self.engine.borrow().capture_bookmark(name));
        cx.notify();
    }

    #[must_use]
    pub fn bookmark(&self, name: &str) -> Option<&ViewportBookmark> {
        self.bookmarks.get(name)
    }

    pub fn remove_bookmark(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let removed = self.bookmarks.remove(name).is_some();
        if removed {
            cx.notify();
        }
        removed
    }

    pub fn goto_bookmark(
        &mut self,
        name: &str,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_reduce_motion(cx);
        self.sync_document(cx);
        let Some(bookmark) = self.bookmark(name).cloned() else {
            return false;
        };
        let source = self.source.read(cx);
        if bookmark
            .focus_root
            .is_some_and(|root| source.node(root).is_none())
        {
            return false;
        }
        let before = self.engine.borrow().view().focus_root();
        let effects = self
            .engine
            .borrow_mut()
            .restore_bookmark(source, &bookmark, transition);
        let root = self.engine.borrow().view().focus_root();
        if before != root {
            self.suppress_external_drag();
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::FocusRootChanged {
                root,
                origin: ChangeOrigin::Programmatic,
            }));
        }
        self.apply_effects(effects, window, cx);
        true
    }

    /// Canvas-local logical pixels occupied by the current minimap.
    #[must_use]
    pub fn minimap_bounds(&self) -> Option<ViewRect> {
        self.engine.borrow().minimap_panel_rect()
    }

    #[must_use]
    pub fn minimap_window_bounds(&self) -> Option<Bounds<Pixels>> {
        let rect = self.minimap_bounds()?;
        Some(Bounds::new(
            view_to_window(self.viewport_bounds.get().origin, rect.origin),
            size(px(rect.size.width), px(rect.size.height)),
        ))
    }

    #[must_use]
    pub fn safe_insets(&self) -> ViewInsets {
        self.engine.borrow().profile().camera.safe_insets
    }

    /// Updates the camera profile, cancelling any active gesture or camera animation.
    pub fn set_safe_insets(&mut self, insets: ViewInsets, cx: &mut Context<Self>) {
        let mut profile = self.profile();
        let insets = insets.sanitized();
        if profile.camera.safe_insets != insets {
            profile.camera.safe_insets = insets;
            self.set_profile(profile, cx);
        }
    }

    #[must_use]
    pub fn occluders(&self) -> Vec<ViewRect> {
        self.engine.borrow().occluders().to_vec()
    }

    /// Replaces the host HUD hit regions in canvas-local logical pixels.
    pub fn set_occluders(&mut self, rects: Vec<ViewRect>, cx: &mut Context<Self>) {
        if self.engine.borrow().occluders() != rects {
            self.engine.borrow_mut().set_occluders(rects);
            self.reconcile_viewport_settle(false, false, cx);
            cx.notify();
        }
    }

    /// Fits a canvas rectangle with padding in addition to the safe insets.
    pub fn fit_bounds(
        &mut self,
        bounds: CanvasRect,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.move_camera(window, cx, |engine, _, size| {
            engine.fit_bounds(bounds, size, padding_px, transition)
        })
    }

    /// Fits a canvas rectangle using explicit insets in place of the profile insets.
    pub fn fit_bounds_with_insets(
        &mut self,
        bounds: CanvasRect,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.move_camera(window, cx, |engine, _, size| {
            engine.fit_bounds_with_insets(bounds, size, insets, transition)
        })
    }

    /// Frames all content using explicit insets.
    pub fn fit_view_with_insets(
        &mut self,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.move_camera(window, cx, |engine, source, size| {
            engine.fit_view_with_insets(source, size, insets, transition)
        })
    }

    /// Fits the visible subset of the requested nodes using explicit insets.
    pub fn fit_nodes_with_insets(
        &mut self,
        nodes: &[NodeId],
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.move_camera(window, cx, |engine, source, size| {
            engine.fit_nodes_with_insets(source, nodes, size, insets, transition)
        })
    }

    /// Places a world point at the center of the explicitly inset viewport.
    pub fn center_on_with_insets(
        &mut self,
        world: CanvasPoint,
        zoom: f32,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.move_camera(window, cx, |engine, _, size| {
            engine.center_on_with_insets(size, world, zoom, insets, transition)
        })
    }

    /// Returns to visible content within the explicitly inset viewport.
    pub fn back_to_content_with_insets(
        &mut self,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.move_camera(window, cx, |engine, source, size| {
            engine.back_to_content_with_insets(source, size, insets, transition)
        })
    }

    /// Frames selected nodes, falling back to the full view when no nodes are selected.
    pub fn fit_selection_with_insets(
        &mut self,
        insets: ViewInsets,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selected: Vec<_> = self.selection().nodes.into_iter().collect();
        if selected.is_empty() {
            self.fit_view_with_insets(insets, transition, window, cx)
        } else {
            self.fit_nodes_with_insets(&selected, insets, transition, window, cx)
        }
    }

    pub fn fit_view(
        &mut self,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_camera(window, cx, |engine, source, size| {
            engine.fit_view(source, size, padding_px, transition)
        });
    }

    pub fn fit_nodes(
        &mut self,
        nodes: &[NodeId],
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_camera(window, cx, |engine, source, size| {
            engine.fit_nodes(source, nodes, size, padding_px, transition)
        });
    }

    pub fn fit_selection(
        &mut self,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected: Vec<_> = self.selection().nodes.into_iter().collect();
        if selected.is_empty() {
            self.fit_view(padding_px, transition, window, cx);
        } else {
            self.fit_nodes(&selected, padding_px, transition, window, cx);
        }
    }

    pub fn set_zoom(
        &mut self,
        zoom: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Give the animator the same screen anchor as the zoom calculation, so a spring
        // keeps the world point under an asymmetric safe area's center pinned throughout.
        if transition.is_some() && self.safe_insets() != ViewInsets::ZERO {
            self.move_camera(window, cx, |engine, _, size| {
                engine.zoom_by(size, zoom / engine.viewport().zoom, transition)
            });
            return;
        }
        self.sync_reduce_motion(cx);
        let viewport = self.viewport_size();
        let Some(center) = self.engine.borrow().safe_viewport_rect(viewport).center() else {
            return;
        };
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let camera = engine.profile().camera;
            let Some(target) = zoom_viewport(
                engine.viewport_destination(),
                center,
                zoom,
                camera.zoom_range.min(),
                camera.zoom_range.max(),
                camera.constraints,
            ) else {
                return;
            };
            match transition {
                Some(transition) => engine.animate_viewport_to(target, transition),
                None => engine.set_viewport(target),
            }
        };
        self.apply_effects(effects, window, cx);
    }

    pub fn reset_zoom(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_zoom(1.0, transition, window, cx);
    }

    pub fn zoom_by(
        &mut self,
        factor: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let desired_zoom = {
            let engine = self.engine.borrow();
            engine.viewport_destination().zoom * factor
        };
        self.set_zoom(desired_zoom, transition, window, cx);
    }

    /// Brings a card into view while preserving keyboard focus and selection.
    pub fn reveal_node(
        &mut self,
        node: NodeId,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> Option<RevealPlan> {
        self.reveal_target(RevealTarget::Node(node), options, transition, cx)
    }

    /// Applies a reveal without taking keyboard focus. Keep the plan to restore the view.
    pub fn reveal_target(
        &mut self,
        target: RevealTarget,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> Option<RevealPlan> {
        self.sync_reduce_motion(cx);
        let (plan, effects) = {
            let source = self.source.read(cx);
            let mut engine = self.engine.borrow_mut();
            engine.sync(source);
            let plan = engine.plan_reveal(source, target, self.viewport_size(), options)?;
            let effects = engine.apply_reveal(source, &plan, transition);
            (plan, effects)
        };
        self.publish_effects(effects, cx);
        cx.notify();
        Some(plan)
    }

    /// Restores the camera, folds and focus root recorded by a reveal.
    pub fn restore_reveal(
        &mut self,
        restore: &RevealRestore,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) {
        self.sync_reduce_motion(cx);
        let effects = {
            let source = self.source.read(cx);
            let mut engine = self.engine.borrow_mut();
            engine.sync(source);
            engine.restore_reveal(source, restore, transition)
        };
        self.publish_effects(effects, cx);
        cx.notify();
    }

    /// Keeps translated world content at its previous screen position.
    pub fn compensate_world_shift(&mut self, world_delta: CanvasPoint, cx: &mut Context<Self>) {
        if !world_delta.is_finite() || world_delta == CanvasPoint::default() {
            return;
        }
        let effects = self.engine.borrow_mut().compensate_world_shift(world_delta);
        self.publish_effects(effects, cx);
    }

    /// Overrides one node's presentation tier, returning whether the override changed.
    pub fn set_node_lod_override(
        &mut self,
        node: NodeId,
        lod: Option<NodeLod>,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self.engine.borrow_mut().set_node_lod_override(node, lod);
        if changed {
            cx.notify();
        }
        changed
    }

    /// Returns all nodes to the scene's normal level-of-detail policy.
    pub fn clear_node_lod_overrides(&mut self, cx: &mut Context<Self>) {
        self.engine.borrow_mut().clear_node_lod_overrides();
        cx.notify();
    }

    /// Reveals folded ancestors and centers the card in the viewport.
    pub fn focus_node(
        &mut self,
        node: NodeId,
        select: bool,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_reduce_motion(cx);
        let (center, unfolded) = {
            let source = self.source.read(cx);
            let mut engine = self.engine.borrow_mut();
            let Some(unfolded) = unfold_ancestors(&mut engine, source, node) else {
                return;
            };
            let visible = engine
                .view()
                .visible_endpoint_or_proxy(node)
                .unwrap_or(node);
            let center = engine
                .view()
                .node_rect(source, visible)
                .and_then(|rect| rect.center());
            (center, unfolded)
        };
        if select {
            self.select_node(Some(node), cx);
        }
        for node in unfolded {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::NodeFoldToggled {
                node,
                collapsed: false,
                view_local: true,
            }));
        }
        if let Some(center) = center {
            self.move_camera(window, cx, |engine, _, size| {
                engine.center_on(size, center, engine.viewport().zoom.max(0.65), transition)
            });
        }
        self.ensure_tick_scheduled(window, cx);
        cx.notify();
    }

    pub fn toggle_collapse(&mut self, node: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_reduce_motion(cx);
        let collapsed = {
            let mut engine = self.engine.borrow_mut();
            if !engine.toggle_view_collapsed(self.source.read(cx), node) {
                return;
            }
            engine.view().is_collapsed(node)
        };
        self.ensure_tick_scheduled(window, cx);
        cx.emit(FlowCanvasEvent::Engine(CanvasEvent::NodeFoldToggled {
            node,
            collapsed,
            view_local: true,
        }));
        cx.notify();
    }

    pub fn set_focus_root(
        &mut self,
        root: Option<NodeId>,
        fit_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_reduce_motion(cx);
        let source = self.source.read(cx);
        if root.is_some_and(|node| source.node(node).is_none()) {
            return;
        }
        let changed = self.engine.borrow_mut().set_focus_root(source, root);
        if changed {
            self.suppress_external_drag();
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::FocusRootChanged {
                root,
                origin: ChangeOrigin::Programmatic,
            }));
            cx.notify();
        }
        if fit_after {
            self.fit_view(
                self.profile().camera.fit_view_padding_px,
                Some(ViewportTransition::FAST),
                window,
                cx,
            );
        }
    }

    pub(super) fn sync_reduce_motion(&mut self, cx: &mut Context<Self>) {
        let reduce_motion = cx.reduce_motion();
        if self.engine.borrow().reduce_motion() != reduce_motion {
            let effects = self
                .engine
                .borrow_mut()
                .set_reduce_motion_with_effects(reduce_motion);
            self.publish_effects(effects, cx);
        }
    }

    fn move_camera(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut CanvasEngine, &S, ViewSize) -> bool,
    ) -> bool {
        self.sync_reduce_motion(cx);
        let (changed, before, viewport) = {
            let mut engine = self.engine.borrow_mut();
            let before = engine.viewport();
            let changed = update(&mut engine, self.source.read(cx), self.viewport_size());
            (changed, before, engine.viewport())
        };
        if viewport != before {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged {
                viewport,
                origin: ChangeOrigin::Programmatic,
            }));
        }
        self.reconcile_viewport_settle(viewport != before, false, cx);
        if changed {
            self.ensure_tick_scheduled(window, cx);
            cx.notify();
        }
        changed
    }

    pub(super) fn reset_viewport_settle_state(&mut self) {
        self.viewport_settle_task = None;
        self.viewport_dirty = false;
        self.was_viewport_moving = false;
    }

    pub(super) fn on_viewport_resized(&mut self, cx: &mut Context<Self>) {
        self.reconcile_viewport_settle(true, true, cx);
    }

    pub(super) fn reconcile_viewport_settle(
        &mut self,
        viewport_changed: bool,
        debounce: bool,
        cx: &mut Context<Self>,
    ) {
        let moving = self.engine.borrow().is_viewport_moving();
        if viewport_changed {
            self.viewport_dirty = true;
        }
        if moving {
            self.was_viewport_moving = true;
            self.viewport_settle_task = None;
            return;
        }
        let ended_motion = std::mem::take(&mut self.was_viewport_moving);
        if !self.viewport_dirty {
            return;
        }
        if !ended_motion && !viewport_changed {
            return;
        }
        if ended_motion || !debounce || self.viewport_settle_delay.is_zero() {
            self.viewport_settle_task = None;
            self.viewport_dirty = false;
            self.emit_viewport_settled(cx);
            return;
        }
        let delay = self.viewport_settle_delay;
        self.viewport_settle_task = Some(cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(delay).await;
            let _ = weak.update(cx, |canvas, cx| {
                canvas.viewport_settle_task = None;
                if canvas.viewport_dirty && !canvas.engine.borrow().is_viewport_moving() {
                    canvas.viewport_dirty = false;
                    canvas.emit_viewport_settled(cx);
                    cx.notify();
                }
            });
        }));
    }

    fn emit_viewport_settled(&self, cx: &mut Context<Self>) {
        let (viewport, lod) = {
            let engine = self.engine.borrow();
            (engine.viewport(), engine.lod())
        };
        cx.emit(FlowCanvasEvent::ViewportSettled {
            viewport,
            viewport_size: self.viewport_size(),
            lod,
        });
    }
}

fn unfold_ancestors(
    engine: &mut CanvasEngine,
    source: &impl GraphSource,
    node: NodeId,
) -> Option<Vec<NodeId>> {
    let facts = source.node(node)?;
    let mut unfolded = Vec::new();
    engine.sync(source);
    let mut ancestor = facts.hierarchy_parent();
    for _ in 0..512 {
        let Some(id) = ancestor else { break };
        if engine.view().is_collapsed(id) && engine.set_view_collapsed(source, id, Some(false)) {
            unfolded.push(id);
        }
        ancestor = source.node(id).and_then(|facts| facts.hierarchy_parent());
    }
    Some(unfolded)
}

#[cfg(test)]
mod tests {
    use super::{CanvasEngine, CanvasPoint, unfold_ancestors};

    #[test]
    fn focus_unfolds_summary_ancestors_and_descendants() {
        use jellyflow::{BranchSummary, Graph, Node};
        let mut graph: Graph = Graph::new();
        let card = || Node::new("topic", CanvasPoint::default(), ());
        let root = graph.add_node(card().with_collapsed(true));
        let member = graph.add_node(card().with_branch_parent(root, 0));
        let summary = graph.add_node(
            card()
                .with_branch_summary(BranchSummary::new(root, [member]))
                .with_collapsed(true),
        );
        let child = graph.add_node(card().with_branch_parent(summary, 0));
        for (target, expected) in [(summary, vec![root]), (child, vec![summary, root])] {
            let mut engine = CanvasEngine::default();
            let unfolded = unfold_ancestors(&mut engine, &graph, target).unwrap();
            assert_eq!(unfolded, expected);
            assert!(engine.view().is_node_effectively_visible(target));
        }
    }
}
