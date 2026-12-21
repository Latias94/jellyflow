use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasEvent, CanvasPoint, CanvasRect, ChangeOrigin,
    DerivedEdgeRoute, GraphCommandTarget, GraphSource, NodeId, NodeLod, RevealOptions,
    RevealOutcome, RevealPlan, RevealRestore, RevealTarget, ViewDelta, ViewInsets, ViewPoint,
    ViewRect, ViewSize, ViewportBookmark, ViewportMetrics, ViewportSettleAction, ViewportSettled,
    ViewportTransform, ViewportTransition,
};
use std::{cell::Ref, time::Duration};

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

    /// Current viewport transform, size, and safe-area insets.
    #[must_use]
    pub fn viewport_metrics(&self) -> ViewportMetrics {
        self.engine.borrow().viewport_metrics(self.viewport_size())
    }

    #[must_use]
    pub fn canvas_to_window(&self, point: CanvasPoint) -> Option<Point<Pixels>> {
        Some(self.view_to_window(point.to_view_point(self.viewport())?))
    }

    #[must_use]
    pub fn window_to_canvas(&self, point: Point<Pixels>) -> Option<CanvasPoint> {
        self.window_to_view(point).to_canvas_point(self.viewport())
    }

    #[must_use]
    pub fn view_to_window(&self, point: ViewPoint) -> Point<Pixels> {
        view_to_window(self.viewport_bounds.get().origin, point)
    }

    #[must_use]
    pub fn window_to_view(&self, point: Point<Pixels>) -> ViewPoint {
        self.local_point(point)
    }

    #[must_use]
    pub fn canvas_rect_to_window(&self, rect: CanvasRect) -> Option<Bounds<Pixels>> {
        Some(self.view_rect_to_window(rect.to_view_rect(self.viewport())?))
    }

    #[must_use]
    pub fn view_rect_to_window(&self, rect: ViewRect) -> Bounds<Pixels> {
        Bounds::new(
            self.view_to_window(rect.origin),
            size(px(rect.size.width), px(rect.size.height)),
        )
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

    /// Moves to a camera transform and records the previous destination in navigation history.
    pub fn navigate_to(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_document(cx);
        self.sync_reduce_motion(cx);
        let effects = self.engine.borrow_mut().navigate_to(target, transition);
        self.apply_effects(effects, window, cx);
    }

    /// Offsets the camera destination by a delta in logical view pixels.
    pub fn pan_by(
        &mut self,
        delta: ViewDelta,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_document(cx);
        self.sync_reduce_motion(cx);
        let effects = self.engine.borrow_mut().pan_by(delta, transition);
        self.apply_effects(effects, window, cx);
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
        let mut engine = self.engine.borrow_mut();
        engine.sync(self.source.read(cx));
        engine.save_bookmark(name);
        drop(engine);
        cx.notify();
    }

    /// Borrows the engine until the returned guard is dropped.
    #[must_use]
    pub fn bookmark(&self, name: &str) -> Option<Ref<'_, ViewportBookmark>> {
        Ref::filter_map(self.engine.borrow(), |engine| engine.bookmark(name)).ok()
    }

    /// Borrows all bookmarks in the order recorded by the view.
    #[must_use]
    pub fn bookmarks(&self) -> Ref<'_, [ViewportBookmark]> {
        Ref::map(self.engine.borrow(), CanvasEngine::bookmarks)
    }

    pub fn remove_bookmark(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        self.sync_document(cx);
        let removed = self.engine.borrow_mut().remove_bookmark(name);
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
        let source = self.source.read(cx);
        // Preserve the adapter's false result for a deleted focus root.
        if self
            .engine
            .borrow()
            .bookmark(name)
            .and_then(|b| b.focus_root)
            .is_some_and(|root| source.node(root).is_none())
        {
            return false;
        }
        let Some(effects) = self
            .engine
            .borrow_mut()
            .goto_bookmark(source, name, transition)
        else {
            return false;
        };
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
        self.minimap_bounds()
            .map(|rect| self.view_rect_to_window(rect))
    }

    /// Places a popover by the live node rectangle inside the unobstructed safe area.
    #[must_use]
    pub fn place_popover_for_node(
        &self,
        node: NodeId,
        size: ViewSize,
        placement: jellyflow::PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
    ) -> Option<ViewRect> {
        let engine = self.engine.borrow();
        let pick_source = self.pick_source.borrow();
        if engine.document_key() != Some(pick_source.document_key())
            || !engine.view().is_node_effectively_visible(node)
        {
            return None;
        }
        let presentation = engine.presentation(&*pick_source);
        let anchor = engine
            .view()
            .effective_node_rect(node, &presentation)?
            .to_view_rect(engine.viewport())?;
        drop(pick_source);
        drop(engine);
        self.place_popover(anchor, size, placement, gap_px, margin_px)
    }

    /// Places a popover around a canvas-local logical pixel point.
    #[must_use]
    pub fn place_popover_at_point(
        &self,
        point: ViewPoint,
        size: ViewSize,
        placement: jellyflow::PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
    ) -> Option<ViewRect> {
        self.place_popover(
            ViewRect::new(point, ViewSize::default()),
            size,
            placement,
            gap_px,
            margin_px,
        )
    }

    fn place_popover(
        &self,
        anchor: ViewRect,
        size: ViewSize,
        placement: jellyflow::PopoverPlacement,
        gap_px: f32,
        margin_px: f32,
    ) -> Option<ViewRect> {
        self.place_overlay(size, |area| {
            jellyflow::place_popover_in_safe_area(anchor, size, area, placement, gap_px, margin_px)
        })
    }

    pub(super) fn place_overlay(
        &self,
        size: ViewSize,
        place: impl Fn(ViewRect) -> ViewRect,
    ) -> Option<ViewRect> {
        let safe = self.safe_insets().inset_rect(self.viewport_size())?;
        let preferred = place(safe);
        if !preferred.is_positive_finite() {
            return None;
        }
        let Some(panel) = self
            .minimap_bounds()
            .and_then(|panel| panel.intersect(safe))
            .filter(|panel| panel.intersects(preferred))
        else {
            return Some(preferred);
        };
        let strips = [
            ViewRect::new(
                safe.origin,
                ViewSize::new(panel.left() - safe.left(), safe.size.height),
            ),
            ViewRect::new(
                ViewPoint::new(panel.right(), safe.top()),
                ViewSize::new(safe.right() - panel.right(), safe.size.height),
            ),
            ViewRect::new(
                safe.origin,
                ViewSize::new(safe.size.width, panel.top() - safe.top()),
            ),
            ViewRect::new(
                ViewPoint::new(safe.left(), panel.bottom()),
                ViewSize::new(safe.size.width, safe.bottom() - panel.bottom()),
            ),
        ];
        strips
            .into_iter()
            .filter(|area| area.is_positive_finite())
            .map(place)
            .filter(|rect| {
                rect.is_positive_finite()
                    && !rect.intersects(panel)
                    && rect.left() >= safe.left()
                    && rect.top() >= safe.top()
                    && rect.right() <= safe.right()
                    && rect.bottom() <= safe.bottom()
            })
            .max_by(|left, right| {
                let fit = |rect: &ViewRect| {
                    (rect.size.width / size.width).min(rect.size.height / size.height)
                };
                fit(left).total_cmp(&fit(right)).then_with(|| {
                    let distance = |rect: &ViewRect| rect.origin.distance_to(preferred.origin);
                    distance(right).total_cmp(&distance(left))
                })
            })
            .or(Some(preferred))
    }

    #[must_use]
    pub fn is_minimap_dragging(&self) -> bool {
        self.engine.borrow().is_minimap_dragging()
    }

    #[must_use]
    pub fn safe_insets(&self) -> ViewInsets {
        self.engine.borrow().profile().camera.safe_insets
    }

    /// Updates the safe area while preserving gestures and camera motion.
    pub fn set_safe_insets(&mut self, insets: ViewInsets, cx: &mut Context<Self>) {
        if self.engine.borrow_mut().set_safe_insets(insets) {
            self.reconcile_viewport_settle(false, cx);
            // Render rechecks needs_tick against the new auto-pan band before painting.
            cx.notify();
        }
    }

    /// Includes host-painted world content in fitting and in the minimap projection.
    pub fn set_extra_content_bounds(
        &mut self,
        bounds: Option<CanvasRect>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_document(cx);
        let changed = self.engine.borrow_mut().set_extra_content_bounds(bounds);
        if changed {
            cx.notify();
        }
        self.publish_pending_events(cx);
        changed
    }

    #[must_use]
    pub fn extra_content_bounds(&self) -> Option<CanvasRect> {
        self.engine.borrow().extra_content_bounds()
    }

    #[must_use]
    pub fn occluders(&self) -> Vec<ViewRect> {
        self.engine.borrow().occluders().to_vec()
    }

    /// Replaces the host HUD hit regions in canvas-local logical pixels.
    pub fn set_occluders(&mut self, rects: Vec<ViewRect>, cx: &mut Context<Self>) {
        if self.engine.borrow().occluders() != rects {
            self.engine.borrow_mut().set_occluders(rects);
            self.reconcile_viewport_settle(false, cx);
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

    /// Fit a world rectangle around a panel in canvas-local logical pixels.
    pub fn fit_bounds_avoiding_panel(
        &mut self,
        bounds: CanvasRect,
        panel: Option<ViewRect>,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.move_camera(window, cx, |engine, _, size| {
            engine.fit_bounds_avoiding_panel(bounds, size, panel, padding_px, transition)
        })
    }

    /// Fit visible document content around the canvas's current minimap.
    pub fn fit_content_avoiding_minimap(
        &mut self,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.fit_content_avoiding_panel(self.minimap_bounds(), padding_px, transition, window, cx)
    }

    /// Fit visible document content around a panel in canvas-local logical pixels.
    pub fn fit_content_avoiding_panel(
        &mut self,
        panel: Option<ViewRect>,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.move_camera(window, cx, |engine, source, size| {
            engine.fit_content_avoiding_panel(source, size, panel, padding_px, transition)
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

    /// Places a world point at the center of the current safe viewport.
    pub fn center_on(
        &mut self,
        world: CanvasPoint,
        zoom: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.move_camera(window, cx, |engine, _, size| {
            engine.center_on(size, world, zoom, transition)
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
        self.move_camera(window, cx, |engine, _, size| {
            engine.set_zoom(size, zoom, transition)
        });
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
        self.move_camera(window, cx, |engine, _, size| {
            engine.zoom_by(size, factor, transition)
        });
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

    /// Reveals a card and schedules any camera motion in the current window.
    pub fn reveal_node_in_window(
        &mut self,
        node: NodeId,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<RevealPlan> {
        self.update_reveal_in_window(window, cx, |engine, source| {
            engine.reveal_node(source, node, options, transition)
        })
    }

    /// Applies a reveal without taking keyboard focus. Keep the plan to restore the view.
    pub fn reveal_target(
        &mut self,
        target: RevealTarget,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> Option<RevealPlan> {
        let plan = self.plan_reveal(target, options, cx)?;
        self.apply_reveal_checked(&plan, transition, cx);
        Some(plan)
    }

    /// Plans a reveal without applying its camera or visibility changes.
    pub fn plan_reveal(
        &mut self,
        target: RevealTarget,
        options: RevealOptions,
        cx: &mut Context<Self>,
    ) -> Option<RevealPlan> {
        self.sync_reduce_motion(cx);
        let source = self.source.read(cx);
        let mut engine = self.engine.borrow_mut();
        engine.sync(source);
        engine.plan_reveal(source, target, self.viewport_size(), options)
    }

    /// Applies a saved plan only if its document, geometry and camera are still current.
    pub fn apply_reveal_checked(
        &mut self,
        plan: &RevealPlan,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> RevealOutcome {
        self.sync_reduce_motion(cx);
        let (outcome, effects) =
            self.engine
                .borrow_mut()
                .apply_reveal_checked(self.source.read(cx), plan, transition);
        if outcome != RevealOutcome::Stale {
            self.publish_effects(effects, cx);
            cx.notify();
        }
        outcome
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

    /// Restores a reveal and starts any return transition in the current window.
    pub fn restore_reveal_in_window(
        &mut self,
        restore: &RevealRestore,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_reveal_in_window(window, cx, |engine, source| {
            Some(((), engine.restore_reveal(source, restore, transition)))
        });
    }

    /// Temporarily reveal a target without taking keyboard focus. Further peeks
    /// retain the original return point until the peek ends or is committed.
    pub fn begin_peek_reveal(
        &mut self,
        target: RevealTarget,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> Option<RevealPlan> {
        self.sync_document(cx);
        self.sync_reduce_motion(cx);
        let (plan, effects) = self.engine.borrow_mut().begin_peek_reveal(
            self.source.read(cx),
            target,
            options,
            transition,
        )?;
        self.publish_effects(effects, cx);
        cx.notify();
        Some(plan)
    }

    /// Begins a peek and starts any camera transition in the current window.
    pub fn begin_peek_reveal_in_window(
        &mut self,
        target: RevealTarget,
        options: RevealOptions,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<RevealPlan> {
        self.update_reveal_in_window(window, cx, |engine, source| {
            engine.begin_peek_reveal(source, target, options, transition)
        })
    }

    /// Restore the camera, folds and selection from the first peek.
    pub fn end_peek_reveal(
        &mut self,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_document(cx);
        self.sync_reduce_motion(cx);
        let effects = self
            .engine
            .borrow_mut()
            .end_peek_reveal(self.source.read(cx), transition);
        let Some(effects) = effects else { return false };
        self.publish_effects(effects, cx);
        cx.notify();
        true
    }

    /// Ends a peek and schedules any return transition in the current window.
    pub fn end_peek_reveal_in_window(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_reveal_in_window(window, cx, |engine, source| {
            engine
                .end_peek_reveal(source, transition)
                .map(|effects| ((), effects))
        })
        .is_some()
    }

    fn update_reveal_in_window<R>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut CanvasEngine, &S) -> Option<(R, CanvasEffects)>,
    ) -> Option<R> {
        self.sync_document(cx);
        self.sync_reduce_motion(cx);
        self.publish_pending_events(cx);
        let (result, effects) = {
            let mut engine = self.engine.borrow_mut();
            update(&mut engine, self.source.read(cx))?
        };
        self.apply_effects(effects, window, cx);
        cx.notify();
        Some(result)
    }

    /// Keep the destination and transfer the return point to the host's navigation stack.
    pub fn commit_peek_reveal(&mut self, cx: &mut Context<Self>) -> Option<RevealRestore> {
        self.sync_document(cx);
        self.sync_reduce_motion(cx);
        let restore = self.engine.borrow_mut().commit_peek_reveal()?;
        cx.notify();
        Some(restore)
    }

    /// Remains true after the camera settles until the peek ends or is committed.
    #[must_use]
    pub fn is_peek_reveal_active(&self) -> bool {
        self.engine.borrow().is_peek_reveal_active()
    }

    /// Start a camera scrub that can be recorded as a single navigation.
    pub fn begin_camera_preview(&mut self, cx: &mut Context<Self>) -> bool {
        self.sync_document(cx);
        let started = self.engine.borrow_mut().begin_camera_preview();
        if started {
            self.reconcile_viewport_settle(false, cx);
            cx.notify();
        }
        started
    }

    #[must_use]
    pub fn is_camera_preview_active(&self) -> bool {
        self.engine.borrow().is_camera_preview_active()
    }

    pub fn preview_viewport(
        &mut self,
        target: ViewportTransform,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_document(cx);
        let effects = self.engine.borrow_mut().preview_viewport(target);
        self.apply_effects(effects, window, cx);
    }

    pub fn commit_camera_preview(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_document(cx);
        self.sync_reduce_motion(cx);
        let effects = self.engine.borrow_mut().commit_camera_preview(transition);
        self.apply_effects(effects, window, cx);
        cx.notify();
    }

    pub fn cancel_camera_preview(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_document(cx);
        self.sync_reduce_motion(cx);
        let effects = self.engine.borrow_mut().cancel_camera_preview(transition);
        self.apply_effects(effects, window, cx);
        cx.notify();
    }

    /// Rebuild transient state while retaining the current document's view.
    pub fn reset_profile_preserving_view(
        &mut self,
        profile: jellyflow::CanvasProfile,
        cx: &mut Context<Self>,
    ) {
        self.sync_document(cx);
        self.reset_input_streams();
        self.capture_focus = None;
        self.cursor = jellyflow::CursorHint::Default;
        let before = self.viewport();
        {
            let mut engine = self.engine.borrow_mut();
            engine.reset_profile_preserving_view(profile);
            engine.sync(self.source.read(cx));
        }
        self.sync_minimap();
        self.publish_pending_events(cx);
        self.publish_camera_change(before, cx);
        self.sync_reduce_motion(cx);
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
        self.sync_document(cx);
        let source = self.source.read(cx);
        if source.node(node).is_none() {
            return;
        }
        let effects = self
            .engine
            .borrow_mut()
            .focus_node(source, node, 0.65, transition);
        self.apply_effects(effects, window, cx);
        if select
            && self
                .engine
                .borrow()
                .view()
                .is_node_effectively_visible(node)
        {
            self.select_node(Some(node), cx);
        }
    }

    pub fn toggle_view_collapsed(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_branch_fold(node, window, cx, |engine, source| {
            engine.toggle_view_collapsed(source, node)
        });
    }

    /// Sets or clears a view-local branch fold override and schedules any expansion motion.
    pub fn set_view_collapsed_with_animation(
        &mut self,
        node: NodeId,
        collapsed: Option<bool>,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_branch_fold(node, window, cx, |engine, source| {
            engine.set_view_collapsed_with_animation(source, node, collapsed, animate)
        })
    }

    fn update_branch_fold(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut CanvasEngine, &S) -> bool,
    ) -> bool {
        let (changed, fold) = self.with_engine_mut_and_tick(window, cx, |engine, source| {
            engine.sync(source);
            let before = engine.view().is_collapsed(node);
            let changed = update(engine, source);
            let after = engine.view().is_collapsed(node);
            (changed, (before != after).then_some(after))
        });
        if let Some(collapsed) = fold {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::NodeFoldToggled {
                node,
                collapsed,
                view_local: true,
            }));
        }
        changed
    }

    /// Sets or clears a view-local container fold override.
    pub fn set_view_container_collapsed_with_animation(
        &mut self,
        container: NodeId,
        collapsed: Option<bool>,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut_and_tick(window, cx, |engine, source| {
            engine
                .set_view_container_collapsed_with_animation(source, container, collapsed, animate)
        })
    }

    /// Toggles a container fold in this view and optionally animates newly visible members.
    pub fn toggle_view_container_collapsed(
        &mut self,
        container: NodeId,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut_and_tick(window, cx, |engine, source| {
            engine.sync(source);
            let collapsed = engine.view().is_container_collapsed(container);
            (collapsed
                || source.node(container).is_some_and(|node| node.is_container)
                || !engine.view().container_children(container).is_empty())
                && engine.set_view_container_collapsed_with_animation(
                    source,
                    container,
                    Some(!collapsed),
                    animate,
                )
        })
    }

    /// Adds or updates view-owned edge routes, leaving authored edge routing intact.
    pub fn set_derived_edge_routes(
        &mut self,
        routes: impl IntoIterator<Item = DerivedEdgeRoute>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_view_projection(cx, |engine, source| {
            engine.set_derived_edge_routes(source, routes)
        })
    }

    pub fn clear_derived_edge_routes(&mut self, cx: &mut Context<Self>) -> bool {
        self.update_view_projection(cx, CanvasEngine::clear_derived_edge_routes)
    }

    /// Replaces the view-local filter for hidden nodes.
    pub fn set_view_hidden_nodes(
        &mut self,
        hidden: impl IntoIterator<Item = NodeId>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_view_projection(cx, |engine, source| {
            engine.set_view_hidden_nodes(source, hidden)
        })
    }

    pub fn clear_view_hidden_nodes(&mut self, cx: &mut Context<Self>) -> bool {
        self.update_view_projection(cx, CanvasEngine::clear_view_hidden_nodes)
    }

    /// Overrides the folded header size for one container in this view.
    /// Pass `None` to fall back to `SceneSettings::collapsed_container_sizing`.
    pub fn set_collapsed_container_size(
        &mut self,
        container: NodeId,
        size: Option<jellyflow::CanvasSize>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_view_projection(cx, |engine, source| {
            engine.set_collapsed_container_size(source, container, size)
        })
    }

    fn update_view_projection(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut CanvasEngine, &S) -> bool,
    ) -> bool {
        self.sync_document(cx);
        let changed = update(&mut self.engine.borrow_mut(), self.source.read(cx));
        self.publish_pending_events(cx);
        if changed {
            cx.notify();
        }
        changed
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
        self.publish_pending_events(cx);
        if changed {
            self.capture_focus = None;
            self.reset_input_streams();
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
        self.sync_document(cx);
        let size = self.viewport_size();
        let (changed, before) = self.with_engine_mut(cx, |engine, source| {
            let before = engine.viewport();
            (update(engine, source, size), before)
        });
        self.publish_pending_events(cx);
        self.publish_camera_change(before, cx);
        if changed {
            self.ensure_tick_scheduled(window, cx);
            cx.notify();
        }
        changed
    }

    fn publish_camera_change(&mut self, before: ViewportTransform, cx: &mut Context<Self>) {
        let viewport = self.viewport();
        if viewport != before {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged {
                viewport,
                origin: ChangeOrigin::Programmatic,
            }));
        }
        self.reconcile_viewport_settle(false, cx);
    }

    pub(super) fn reset_viewport_settle_state(&mut self) {
        self.cancel_settle_timer();
        self.viewport_settle
            .reset(self.viewport(), self.viewport_size());
    }

    fn cancel_settle_timer(&mut self) {
        self.viewport_settle_generation = self.viewport_settle_generation.wrapping_add(1);
        self.viewport_settle_task = None;
    }

    // Round away float noise at common millisecond deadlines (e.g. 150 ms).
    pub(super) const fn settle_duration(secs: f32) -> Duration {
        Duration::from_micros((secs as f64 * 1e6 + 0.5) as u64)
    }

    pub(super) fn reconcile_viewport_settle(&mut self, debounce: bool, cx: &mut Context<Self>) {
        let size = self.viewport_size();
        if !size.is_positive_finite() {
            return;
        }
        let action = {
            let engine = self.engine.borrow();
            // A captured pan starts on press, even if the pointer never moves. For
            // direct manipulation compare the release against the pre-press camera.
            // A pending timer or continuous motion still needs immediate reconciliation.
            if engine.captured_button().is_some()
                && engine.is_viewport_moving()
                && !engine.needs_tick()
                && !self.viewport_settle.is_pending()
            {
                return;
            }
            self.viewport_settle.reconcile(
                engine.viewport(),
                size,
                engine.lod(),
                engine.is_viewport_moving(),
                debounce,
            )
        };
        if self.viewport_settle_task.is_some() && !self.viewport_settle.is_pending() {
            self.cancel_settle_timer();
        }
        match action {
            ViewportSettleAction::Settled(settled) => {
                let effects = self.engine.borrow_mut().on_viewport_settle_timer_elapsed();
                Self::emit_viewport_settled(settled, cx);
                if effects.redraw {
                    cx.notify();
                }
            }
            ViewportSettleAction::ScheduleAfterSecs(secs) => {
                self.cancel_settle_timer();
                let generation = self.viewport_settle_generation;
                let delay = Self::settle_duration(secs);
                self.viewport_settle_task = Some(cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = weak.update(cx, |canvas, cx| {
                        canvas.sync_document(cx);
                        if generation != canvas.viewport_settle_generation {
                            return;
                        }
                        canvas.viewport_settle_task = None;
                        let (settled, redraw) = {
                            let mut engine = canvas.engine.borrow_mut();
                            let effects = engine.on_viewport_settle_timer_elapsed();
                            let settled = canvas.viewport_settle.on_timer_elapsed(
                                engine.viewport(),
                                canvas.viewport_size(),
                                engine.lod(),
                                engine.is_viewport_moving(),
                            );
                            (settled, effects.redraw)
                        };
                        if let Some(settled) = settled {
                            Self::emit_viewport_settled(settled, cx);
                            cx.notify();
                        } else if redraw {
                            cx.notify();
                        }
                    });
                }));
            }
            _ => {
                if !self.viewport_settle.is_pending() {
                    let effects = self.engine.borrow_mut().on_viewport_settle_timer_elapsed();
                    if effects.redraw {
                        cx.notify();
                    }
                }
            }
        }
    }

    fn emit_viewport_settled(settled: ViewportSettled, cx: &mut Context<Self>) {
        cx.emit(FlowCanvasEvent::ViewportSettled {
            viewport: settled.viewport,
            viewport_size: settled.viewport_size,
            lod: settled.lod,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{CanvasEngine, CanvasPoint};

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
            let unfolded = engine.unfold_ancestors(&graph, target);
            assert_eq!(unfolded, expected);
            assert!(engine.view().is_node_effectively_visible(target));
        }
    }
}
