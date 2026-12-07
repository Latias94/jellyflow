use gpui_kit::{Context, Window};
use jellyflow::{
    CanvasEngine, CanvasEvent, CanvasPoint, CanvasRect, ChangeOrigin, NodeId, ViewPoint, ViewSize,
    ViewportTransform, ViewportTransition, fit_viewport, zoom_viewport,
};

use crate::source::CanvasDataSource;

use super::{FlowCanvas, FlowCanvasEvent};

impl<S: CanvasDataSource> FlowCanvas<S> {
    #[must_use]
    pub fn viewport(&self) -> ViewportTransform {
        self.engine.borrow().view.viewport
    }

    #[must_use]
    pub fn viewport_size(&self) -> ViewSize {
        let b = self.viewport_bounds.get();
        ViewSize::new(b.size.width.as_f32(), b.size.height.as_f32())
    }

    /// Returns whether an earlier camera stop is available.
    #[must_use]
    pub fn can_navigate_back(&self) -> bool {
        self.engine
            .borrow()
            .session
            .viewport_history()
            .can_go_back()
    }

    /// Returns whether a later camera stop is available.
    #[must_use]
    pub fn can_navigate_forward(&self) -> bool {
        self.engine
            .borrow()
            .session
            .viewport_history()
            .can_go_forward()
    }

    /// Restores the previous camera stop.
    pub fn navigate_back(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_viewport_history(false, transition, window, cx);
    }

    /// Restores the next camera stop.
    pub fn navigate_forward(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_viewport_history(true, transition, window, cx);
    }

    /// Saves the current camera and focus root under `name`.
    pub fn save_bookmark(&mut self, name: impl Into<String>, cx: &mut Context<Self>) {
        self.engine.borrow_mut().view.save_bookmark(name);
        cx.notify();
    }

    /// Removes a saved bookmark and returns whether it existed.
    pub fn remove_bookmark(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let removed = self.engine.borrow_mut().view.remove_bookmark(name);
        if removed {
            cx.notify();
        }
        removed
    }

    /// Restores a named camera and its focus root, clearing focus if the saved node is gone.
    pub fn goto_bookmark(
        &mut self,
        name: &str,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let saved = self
            .engine
            .borrow()
            .view
            .bookmark(name)
            .map(|bookmark| (bookmark.viewport, bookmark.focus_root));
        let Some((target, focus_root)) = saved.filter(|(target, _)| target.is_valid()) else {
            return false;
        };
        let focus_root = focus_root.filter(|&root| self.source.read(cx).node(root).is_some());
        self.set_focus_root(focus_root, false, window, cx);
        self.navigate_to_viewport(target, transition, window, cx);
        true
    }

    /// Fits all visible nodes in the current viewport, optionally animating smoothly.
    pub fn fit_view(
        &mut self,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp_size = self.viewport_size();
        if !vp_size.is_positive_finite() {
            return;
        }
        let target = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            let config = engine.session.controller().config;
            let (lo, hi) = normalize_zoom_bounds(config.min_zoom, config.max_zoom);
            engine
                .view
                .content_bounds(src, false)
                .and_then(|bounds| fit_viewport(bounds, vp_size, padding_px, lo, hi))
        };
        if let Some(target) = target {
            self.navigate_to_viewport(target, transition, window, cx);
        }
    }

    /// Fits an explicit slice of `nodes` cleanly into the current viewport.
    pub fn fit_nodes(
        &mut self,
        nodes: &[NodeId],
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp_size = self.viewport_size();
        if !vp_size.is_positive_finite() || nodes.is_empty() {
            return;
        }
        let target = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            let config = engine.session.controller().config;
            let (lo, hi) = normalize_zoom_bounds(config.min_zoom, config.max_zoom);
            let mut combined: Option<CanvasRect> = None;
            for &id in nodes {
                if let Some(rect) = engine.view.node_rect(src, id) {
                    combined = Some(match combined {
                        None => rect,
                        Some(acc) => acc.union(rect).unwrap_or(acc),
                    });
                }
            }
            combined.and_then(|bounds| fit_viewport(bounds, vp_size, padding_px, lo, hi))
        };
        if let Some(target) = target {
            self.navigate_to_viewport(target, transition, window, cx);
        }
    }

    /// Fits the current node selection (or falls back to [`Self::fit_view`] if none is selected).
    pub fn fit_selection(
        &mut self,
        padding_px: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected: Vec<NodeId> = self
            .engine
            .borrow()
            .view
            .selection
            .nodes
            .iter()
            .copied()
            .collect();
        if selected.is_empty() {
            self.fit_view(padding_px, transition, window, cx);
        } else {
            self.fit_nodes(&selected, padding_px, transition, window, cx);
        }
    }

    /// Sets the viewport zoom to an exact factor around the center of the viewport, clamping to
    /// configured `[min_zoom, max_zoom]` and emitting [`CanvasEvent::ViewportChanged`].
    pub fn set_zoom(
        &mut self,
        zoom: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !zoom.is_finite() || zoom <= 0.0 {
            return;
        }
        let vp_size = self.viewport_size();
        let center = if vp_size.is_positive_finite() {
            ViewPoint::new(vp_size.width * 0.5, vp_size.height * 0.5)
        } else {
            ViewPoint::default()
        };
        let target = {
            let engine = self.engine.borrow();
            let base = engine
                .session
                .viewport_animator()
                .target()
                .unwrap_or(engine.view.viewport);
            let controller = engine.session.controller();
            let config = controller.config;
            zoom_viewport(
                base,
                center,
                zoom,
                config.min_zoom,
                config.max_zoom,
                controller.constraints,
            )
        };
        if let Some(target) = target {
            self.set_or_animate_viewport(target, transition, window, cx);
        }
    }

    /// Resets viewport zoom to 100% (`1.0`) around the center of the viewport.
    pub fn reset_zoom(
        &mut self,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_zoom(1.0, transition, window, cx);
    }

    /// Pans/zooms to center `node` in the viewport (and optionally selects it).
    ///
    /// If `node` is hidden inside a collapsed ancestor branch, this unfolds those view-local
    /// ancestors so the target card is revealed before framing it.
    pub fn focus_node(
        &mut self,
        node: NodeId,
        select: bool,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vp_size = self.viewport_size();
        let (unfolded, selection_changed, target) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.sync(src);
            if src.node(node).is_none() {
                return;
            }

            // Reveal `node` if any branch ancestor is collapsed.
            let mut unfolded = Vec::new();
            let mut cursor = src.node(node).and_then(|f| f.branch_parent);
            let mut guard = 0_usize;
            while let Some(anc) = cursor {
                guard += 1;
                if guard > 512 {
                    break;
                }
                if engine.view.is_collapsed(anc) {
                    engine.view.set_view_collapsed(src, anc, Some(false));
                    unfolded.push(anc);
                }
                cursor = src.node(anc).and_then(|f| f.branch_parent);
            }
            if !unfolded.is_empty() {
                engine.sync(src);
            }

            let selection_changed = if select {
                let prev = engine.view.selection.clone();
                engine.view.selection.nodes.clear();
                engine.view.selection.edges.clear();
                engine.view.selection.nodes.insert(node);
                (engine.view.selection != prev).then(|| engine.view.selection.clone())
            } else {
                None
            };

            let target = if !vp_size.is_positive_finite() {
                None
            } else {
                let frame_node = if engine.view.is_node_effectively_visible(node) {
                    node
                } else {
                    engine.view.visible_endpoint_or_proxy(node).unwrap_or(node)
                };
                engine.view.node_rect(src, frame_node).and_then(|rect| {
                    let center = rect.center()?;
                    let config = engine.session.controller().config;
                    let (lo, hi) = normalize_zoom_bounds(config.min_zoom, config.max_zoom);
                    let zoom = engine.view.viewport.zoom.max(0.65).clamp(lo, hi);
                    let pan = CanvasPoint::new(
                        vp_size.width * 0.5 / zoom - center.x,
                        vp_size.height * 0.5 / zoom - center.y,
                    );
                    ViewportTransform::new(pan, zoom)
                })
            };
            (unfolded, selection_changed, target)
        };

        if !unfolded.is_empty() || selection_changed.is_some() {
            cx.notify();
        }
        for anc in unfolded {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::NodeFoldToggled {
                node: anc,
                collapsed: false,
                view_local: true,
            }));
        }
        if let Some(selection) = selection_changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged {
                selection,
                origin: ChangeOrigin::Programmatic,
            }));
        }
        if let Some(target) = target {
            self.navigate_to_viewport(target, transition, window, cx);
        } else {
            cx.notify();
        }
    }

    /// Zooms smoothly around the center of the canvas viewport by `factor`, accumulating cleanly
    /// across rapid consecutive clicks and honoring `ViewportConstraints` and inverted bounds.
    pub fn zoom_by(
        &mut self,
        factor: f32,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let vp_size = self.viewport_size();
        let center = if vp_size.is_positive_finite() {
            ViewPoint::new(vp_size.width * 0.5, vp_size.height * 0.5)
        } else {
            ViewPoint::default()
        };
        let target = {
            let engine = self.engine.borrow();
            let base = engine
                .session
                .viewport_animator()
                .target()
                .unwrap_or(engine.view.viewport);
            let controller = engine.session.controller();
            let config = controller.config;
            let desired_zoom = base.zoom * factor;
            zoom_viewport(
                base,
                center,
                desired_zoom,
                config.min_zoom,
                config.max_zoom,
                controller.constraints,
            )
        };
        if let Some(target) = target {
            self.set_or_animate_viewport(target, transition, window, cx);
        }
    }

    /// Toggles the view-local collapse override for `node` and emits
    /// [`CanvasEvent::NodeFoldToggled`].
    pub fn toggle_collapse(&mut self, node: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let (changed, collapsed, started) = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            engine.set_reduce_motion(cx.reduce_motion());
            let changed = engine.toggle_view_collapsed(src, node);
            let collapsed = engine.view.is_collapsed(node);
            let started = engine.session.needs_tick();
            (changed, collapsed, started)
        };
        if !changed {
            return;
        }
        self.prune_editing_node();
        if started {
            self.ensure_tick_scheduled(window, cx);
        }
        cx.emit(FlowCanvasEvent::Engine(CanvasEvent::NodeFoldToggled {
            node,
            collapsed,
            view_local: true,
        }));
        cx.notify();
    }

    /// Sets or clears the view-local focus-hoist root (subtree focus mode), emitting
    /// [`CanvasEvent::FocusRootChanged`] when the focus root changes.
    pub fn set_focus_root(
        &mut self,
        root: Option<NodeId>,
        fit_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed = {
            let mut engine = self.engine.borrow_mut();
            let src = self.source.read(cx);
            if let Some(id) = root
                && src.node(id).is_none()
            {
                return;
            }
            let prev = engine.view.focus_root();
            engine.view.set_focus_root(src, root);
            engine.sync(src);
            prev != engine.view.focus_root()
        };
        self.prune_editing_node();
        if changed {
            cx.emit(FlowCanvasEvent::Engine(CanvasEvent::FocusRootChanged {
                root,
                origin: ChangeOrigin::Programmatic,
            }));
        }
        if fit_after {
            let padding = self.engine.borrow().session.bindings().fit_view_padding_px;
            self.fit_view(padding, Some(ViewportTransition::FAST), window, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn set_or_animate_viewport(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let reduce = cx.reduce_motion();
            let CanvasEngine { view, session } = &mut *engine;
            match transition {
                Some(tr) if !reduce => session.animate_viewport_to(view, target, tr),
                _ => session.set_viewport(view, target),
            }
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn navigate_to_viewport(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let transition = transition.filter(|_| !cx.reduce_motion());
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let CanvasEngine { view, session } = &mut *engine;
            session.navigate_to(view, target, transition)
        };
        self.apply_session_effects(effects, window, cx);
    }

    fn navigate_viewport_history(
        &mut self,
        forward: bool,
        transition: Option<ViewportTransition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let transition = transition.filter(|_| !cx.reduce_motion());
        let effects = {
            let mut engine = self.engine.borrow_mut();
            let CanvasEngine { view, session } = &mut *engine;
            if forward {
                session.navigate_forward(view, transition)
            } else {
                session.navigate_back(view, transition)
            }
        };
        self.apply_session_effects(effects, window, cx);
    }
}

fn normalize_zoom_bounds(min_zoom: f32, max_zoom: f32) -> (f32, f32) {
    let a = if min_zoom.is_finite() && min_zoom > 0.0 {
        min_zoom
    } else {
        0.1
    };
    let b = if max_zoom.is_finite() && max_zoom > 0.0 {
        max_zoom
    } else {
        4.0
    };
    if a <= b { (a, b) } else { (b, a) }
}
