use jellyflow::{
    CanvasEngine, CanvasEvent, ChangeOrigin, GraphCommandTarget, NodeId, ViewPoint, ViewSize,
    ViewportBookmark, ViewportTransform, ViewportTransition, zoom_viewport,
};

use crate::backend::*;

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
        let effects = self
            .engine
            .borrow_mut()
            .navigate_back(transition.filter(|_| !cx.reduce_motion()));
        self.apply_effects(effects, window, cx);
    }

    pub fn navigate_forward(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let effects = self
            .engine
            .borrow_mut()
            .navigate_forward(transition.filter(|_| !cx.reduce_motion()));
        self.apply_effects(effects, window, cx);
    }

    pub fn save_bookmark(&mut self, name: impl Into<String>, cx: &mut Context<Self>) {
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
        let Some(bookmark) = self.bookmark(name).cloned() else {
            return false;
        };
        let root = bookmark
            .focus_root
            .filter(|&node| self.source.read(cx).node(node).is_some());
        self.set_focus_root(root, false, window, cx);
        let effects = self.engine.borrow_mut().navigate_to(
            bookmark.viewport,
            transition.filter(|_| !cx.reduce_motion()),
        );
        self.apply_effects(effects, window, cx);
        true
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
        let viewport = self.viewport_size();
        let center = ViewPoint::new(viewport.width * 0.5, viewport.height * 0.5);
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
                Some(transition) if !cx.reduce_motion() => {
                    engine.animate_viewport_to(target, transition)
                }
                _ => engine.set_viewport(target),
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

    /// Reveals folded ancestors and centers the card in the viewport.
    pub fn focus_node(
        &mut self,
        node: NodeId,
        select: bool,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut unfolded = Vec::new();
        let center = {
            let source = self.source.read(cx);
            let Some(facts) = source.node(node) else {
                return;
            };
            let mut engine = self.engine.borrow_mut();
            engine.set_reduce_motion(cx.reduce_motion());
            let mut ancestor = facts.branch_parent;
            for _ in 0..512 {
                let Some(id) = ancestor else {
                    break;
                };
                if engine.view().is_collapsed(id)
                    && engine.set_view_collapsed(source, id, Some(false))
                {
                    unfolded.push(id);
                }
                ancestor = source.node(id).and_then(|facts| facts.branch_parent);
            }
            let visible = engine
                .view()
                .visible_endpoint_or_proxy(node)
                .unwrap_or(node);
            engine
                .view()
                .node_rect(source, visible)
                .and_then(|rect| rect.center())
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
        let collapsed = {
            let mut engine = self.engine.borrow_mut();
            engine.set_reduce_motion(cx.reduce_motion());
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

    fn move_camera(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut CanvasEngine, &S, ViewSize) -> bool,
    ) -> bool {
        let (changed, before, viewport) = {
            let mut engine = self.engine.borrow_mut();
            if engine.reduce_motion() != cx.reduce_motion() {
                engine.set_reduce_motion(cx.reduce_motion());
            }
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
