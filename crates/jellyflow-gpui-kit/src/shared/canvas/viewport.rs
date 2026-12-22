use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasEvent, CanvasPoint, CanvasRect, ChangeOrigin,
    DerivedEdgeRoute, GraphCommandTarget, GraphSource, NodeId, NodeLod, RevealOptions,
    RevealOutcome, RevealPlan, RevealRestore, RevealTarget, ViewDelta, ViewInsets, ViewPoint,
    ViewRect, ViewSize, ViewportBookmark, ViewportMetrics, ViewportTransform, ViewportTransition,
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
        self.update_effects(Some(window), cx, |engine, _| {
            engine.navigate_to(target, transition)
        });
    }

    /// Offsets the camera destination by a delta in logical view pixels.
    pub fn pan_by(
        &mut self,
        delta: ViewDelta,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(Some(window), cx, |engine, _| {
            engine.pan_by(delta, transition)
        });
    }

    pub fn navigate_back(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(Some(window), cx, |engine, _| {
            engine.navigate_back(transition)
        });
    }

    pub fn navigate_forward(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(Some(window), cx, |engine, _| {
            engine.navigate_forward(transition)
        });
    }

    pub fn save_bookmark(&mut self, name: impl Into<String>, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, source| {
            engine.sync(source);
            engine.save_bookmark(name);
        });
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
        self.with_engine_mut(cx, |engine, _| engine.remove_bookmark(name))
    }

    pub fn goto_bookmark(
        &mut self,
        name: &str,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            let source = canvas.source.read(cx);
            engine.sync(source);
            let effects = engine
                .bookmark(name)
                .filter(|b| b.focus_root.is_none_or(|root| source.node(root).is_some()))
                .cloned()
                .map(|b| engine.restore_bookmark(source, &b, transition));
            (effects.is_some(), effects)
        })
    }

    #[must_use]
    pub fn bookmark_cloned(&self, name: &str) -> Option<ViewportBookmark> {
        self.engine().bookmark(name).cloned()
    }

    #[must_use]
    pub fn bookmarks_snapshot(&self) -> Vec<ViewportBookmark> {
        self.engine().bookmarks().to_vec()
    }

    #[must_use]
    pub fn capture_bookmark(&self, name: impl Into<String>) -> Option<ViewportBookmark> {
        Some(self.engine.try_borrow().ok()?.capture_bookmark(name))
    }

    pub fn restore_bookmark(
        &mut self,
        bookmark: &ViewportBookmark,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            let source = canvas.source.read(cx);
            let valid = bookmark
                .focus_root
                .is_none_or(|id| source.node(id).is_some())
                && bookmark.viewport.zoom.is_finite()
                && bookmark.viewport.zoom > 0.
                && bookmark.viewport.pan.is_finite();
            (
                valid,
                valid.then(|| engine.restore_bookmark(source, bookmark, transition)),
            )
        })
    }

    #[must_use]
    pub fn visible_canvas_rect(&self) -> Option<CanvasRect> {
        self.engine().visible_canvas_rect(self.viewport_size())
    }

    #[must_use]
    pub fn safe_canvas_rect(&self) -> Option<CanvasRect> {
        self.engine().safe_canvas_rect(self.viewport_size())
    }

    #[must_use]
    pub fn node_screen_bounds(&self, node: NodeId, cx: &App) -> Option<Bounds<Pixels>> {
        self.canvas_rect_to_window(self.engine().presented_rect(self.source.read(cx), node)?)
    }

    #[must_use]
    pub fn save_view_state(&self) -> Option<jellyflow::ViewState> {
        Some(self.engine.try_borrow().ok()?.save_view_state())
    }

    pub fn try_restore_view_state(
        &mut self,
        state: &jellyflow::ViewState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), jellyflow::ViewStateMismatch> {
        let result = self.mutate_engine(Some(window), cx, |canvas, engine, cx| {
            match engine.try_restore_view_state(canvas.source.read(cx), state) {
                Ok(effects) => (Ok(()), Some(effects)),
                Err(e) => (Err(e), None),
            }
        });
        if result.is_ok() {
            self.reset_input_streams();
            self.capture_focus = None;
        }
        result
    }

    pub fn zoom_at(
        &mut self,
        anchor: Point<Pixels>,
        zoom: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let anchor = self.window_to_view(anchor);
        self.move_camera(window, cx, |engine, _, size| {
            engine.zoom_at(size, anchor, zoom, transition)
        })
    }

    pub fn focus_node_with(
        &mut self,
        node: NodeId,
        options: jellyflow::FocusOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(Some(window), cx, |engine, source| {
            engine.focus_node_with(source, node, options)
        });
    }

    pub fn fit_subtree(
        &mut self,
        root: NodeId,
        max_depth: Option<usize>,
        min_zoom: Option<f32>,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(Some(window), cx, |engine, source| {
            engine.fit_subtree(source, root, max_depth, min_zoom, transition)
        });
    }

    pub fn settle_animations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_effects(Some(window), cx, |engine, _| engine.settle_animations());
    }

    pub fn cancel_active_gesture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_input_streams();
        self.update_effects(Some(window), cx, |engine, _| engine.cancel_active_gesture());
    }

    pub fn set_view_collapsed_to_depth(
        &mut self,
        max_depth: usize,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(Some(window), cx, |engine, source| {
            engine.set_view_collapsed_to_depth(source, max_depth, animate)
        });
    }

    pub fn expand_all_view_folds(
        &mut self,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(Some(window), cx, |engine, source| {
            engine.expand_all_view_folds(source, animate)
        });
    }

    pub fn clear_view_fold_overrides(
        &mut self,
        animate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(Some(window), cx, |engine, source| {
            engine.clear_view_fold_overrides(source, animate)
        });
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
        self.with_engine_mut(cx, |engine, _| engine.set_safe_insets(insets));
    }

    /// Includes host-painted world content in fitting and in the minimap projection.
    pub fn set_extra_content_bounds(
        &mut self,
        bounds: Option<CanvasRect>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut(cx, |engine, _| engine.set_extra_content_bounds(bounds))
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
        if self.engine().occluders() != rects {
            self.with_engine_mut(cx, |engine, _| engine.set_occluders(rects));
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
        self.update_reveal(Some(window), cx, |engine, source| {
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
        let size = self.viewport_size();
        self.with_engine_mut(cx, |engine, source| {
            engine.sync(source);
            engine.plan_reveal(source, target, size, options)
        })
    }

    /// Applies a saved plan only if its document, geometry and camera are still current.
    pub fn apply_reveal_checked(
        &mut self,
        plan: &RevealPlan,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> RevealOutcome {
        self.mutate_engine(None, cx, |canvas, engine, cx| {
            let (outcome, effects) =
                engine.apply_reveal_checked(canvas.source.read(cx), plan, transition);
            (outcome, Some(effects))
        })
    }

    /// Restores the camera, folds and focus root recorded by a reveal.
    pub fn restore_reveal(
        &mut self,
        restore: &RevealRestore,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(None, cx, |engine, source| {
            engine.restore_reveal(source, restore, transition)
        });
    }

    /// Restores a reveal and starts any return transition in the current window.
    pub fn restore_reveal_in_window(
        &mut self,
        restore: &RevealRestore,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_reveal(Some(window), cx, |engine, source| {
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
        self.update_reveal(None, cx, |engine, source| {
            engine.begin_peek_reveal(source, target, options, transition)
        })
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
        self.update_reveal(Some(window), cx, |engine, source| {
            engine.begin_peek_reveal(source, target, options, transition)
        })
    }

    /// Restore the camera, folds and selection from the first peek.
    pub fn end_peek_reveal(
        &mut self,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_reveal(None, cx, |engine, source| {
            engine
                .end_peek_reveal(source, transition)
                .map(|effects| ((), effects))
        })
        .is_some()
    }

    /// Ends a peek and schedules any return transition in the current window.
    pub fn end_peek_reveal_in_window(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_reveal(Some(window), cx, |engine, source| {
            engine
                .end_peek_reveal(source, transition)
                .map(|effects| ((), effects))
        })
        .is_some()
    }

    fn update_reveal<R>(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut CanvasEngine, &S) -> Option<(R, CanvasEffects)>,
    ) -> Option<R> {
        self.mutate_engine(window, cx, |canvas, engine, cx| {
            update(engine, canvas.source.read(cx)).unzip()
        })
    }

    /// Keep the destination and transfer the return point to the host's navigation stack.
    pub fn commit_peek_reveal(&mut self, cx: &mut Context<Self>) -> Option<RevealRestore> {
        self.with_engine_mut(cx, |engine, _| engine.commit_peek_reveal())
    }

    /// Remains true after the camera settles until the peek ends or is committed.
    #[must_use]
    pub fn is_peek_reveal_active(&self) -> bool {
        self.engine.borrow().is_peek_reveal_active()
    }

    /// Start a camera scrub that can be recorded as a single navigation.
    pub fn begin_camera_preview(&mut self, cx: &mut Context<Self>) -> bool {
        self.with_engine_mut(cx, |engine, _| engine.begin_camera_preview())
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
        self.update_effects(Some(window), cx, |engine, _| {
            engine.preview_viewport(target)
        });
    }

    pub fn commit_camera_preview(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(Some(window), cx, |engine, _| {
            engine.commit_camera_preview(transition)
        });
    }

    pub fn cancel_camera_preview(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_effects(Some(window), cx, |engine, _| {
            engine.cancel_camera_preview(transition)
        });
    }

    /// Rebuild transient state while retaining the current document's view.
    pub fn reset_profile_preserving_view(
        &mut self,
        profile: jellyflow::CanvasProfile,
        cx: &mut Context<Self>,
    ) {
        self.reset_input_streams();
        self.capture_focus = None;
        self.cursor = jellyflow::CursorHint::Default;
        let before = self.viewport();
        let delay = self.viewport_settle_delay.as_secs_f32();
        self.with_engine_mut(cx, |engine, source| {
            engine.reset_profile_preserving_view(profile);
            engine.set_viewport_settle_delay_secs(delay);
            engine.sync(source);
        });
        self.sync_minimap();
        self.publish_camera_change(before, cx);
    }

    /// Keeps translated world content at its previous screen position.
    pub fn compensate_world_shift(&mut self, world_delta: CanvasPoint, cx: &mut Context<Self>) {
        if !world_delta.is_finite() || world_delta == CanvasPoint::default() {
            return;
        }
        self.update_effects(None, cx, |engine, _| {
            engine.compensate_world_shift(world_delta)
        });
    }

    /// Overrides one node's presentation tier, returning whether the override changed.
    pub fn set_node_lod_override(
        &mut self,
        node: NodeId,
        lod: Option<NodeLod>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.with_engine_mut(cx, |engine, _| engine.set_node_lod_override(node, lod))
    }

    /// Returns all nodes to the scene's normal level-of-detail policy.
    pub fn clear_node_lod_overrides(&mut self, cx: &mut Context<Self>) {
        self.with_engine_mut(cx, |engine, _| engine.clear_node_lod_overrides());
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
        self.focus_node_with(
            node,
            jellyflow::FocusOptions::default()
                .with_select(select)
                .with_transition(transition),
            window,
            cx,
        );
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
        self.with_engine_mut(cx, update)
    }

    pub fn set_focus_root(
        &mut self,
        root: Option<NodeId>,
        fit_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if root.is_some_and(|node| self.source.read(cx).node(node).is_none()) {
            return;
        }
        let changed = self.with_engine_mut_and_tick(window, cx, |engine, source| {
            engine.set_focus_root(source, root)
        });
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
        if self.engine.borrow().system_reduce_motion() != reduce_motion {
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
        let size = self.viewport_size();
        let (changed, before) = self.with_engine_mut_and_tick(window, cx, |engine, source| {
            let before = engine.viewport();
            (update(engine, source, size), before)
        });
        self.publish_camera_change(before, cx);
        changed
    }

    pub(super) fn publish_camera_change(
        &mut self,
        before: ViewportTransform,
        cx: &mut Context<Self>,
    ) {
        let viewport = self.viewport();
        if viewport != before {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::ViewportChanged {
                viewport,
                origin: ChangeOrigin::Programmatic,
            }));
        }
        self.reconcile_viewport_settle(cx);
    }

    // Round away float noise at common millisecond deadlines (e.g. 150 ms).
    pub(super) const fn settle_duration(secs: f32) -> Duration {
        Duration::from_micros((secs as f64 * 1e6 + 0.5) as u64)
    }

    pub(super) fn publish_settled(
        &mut self,
        viewport: ViewportTransform,
        viewport_size: ViewSize,
        lod: NodeLod,
        cx: &mut Context<Self>,
    ) {
        // Suppress unchanged pan releases even during unrelated visual animations.
        if viewport_size.is_positive_finite()
            && (
                self.last_announced_viewport,
                self.last_announced_viewport_size,
            ) != (viewport, viewport_size)
        {
            self.last_announced_viewport = viewport;
            self.last_announced_viewport_size = viewport_size;
            cx.emit(FlowCanvasEvent::ViewportSettled {
                viewport,
                viewport_size,
                lod,
            });
        }
    }

    pub(super) fn reconcile_viewport_settle(&mut self, cx: &mut Context<Self>) {
        let wake = self.engine.borrow().pending_viewport_settle_wake();
        let Some(wake) = wake else {
            self.viewport_settle_task = None;
            // Raw engine edits and bool-returning camera helpers can discard CanvasEffects.
            if !self.engine().is_viewport_moving()
                && (
                    self.last_announced_viewport,
                    self.last_announced_viewport_size,
                ) != (self.viewport(), self.viewport_size())
            {
                self.publish_settled(self.viewport(), self.viewport_size(), self.lod(), cx);
            }
            return;
        };
        if wake.delay_secs == 0. {
            let effects = self
                .engine_mut()
                .on_viewport_settle_timer_elapsed_for(wake.generation);
            self.publish_effects(effects, cx);
            return;
        }
        if self
            .viewport_settle_task
            .as_ref()
            .is_some_and(|(current, _)| *current == wake)
        {
            return;
        }
        let delay = Self::settle_duration(wake.delay_secs);
        let task = cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(delay).await;
            let _ = weak.update(cx, |canvas, cx| {
                canvas.sync_document(cx);
                if canvas.engine().pending_viewport_settle_wake() != Some(wake) {
                    canvas.reconcile_viewport_settle(cx);
                    return;
                }
                let effects = canvas
                    .engine_mut()
                    .on_viewport_settle_timer_elapsed_for(wake.generation);
                canvas.publish_effects(effects, cx);
            });
        });
        self.viewport_settle_task = Some((wake, task));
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
