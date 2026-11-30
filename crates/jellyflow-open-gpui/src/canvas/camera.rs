use jellyflow::{
    CanvasPoint, CanvasRect, NodeId, SelectionMode, ViewPoint, ViewSize, ViewportTransform,
    ViewportTransition, constrain_viewport, fit_viewport, zoom_viewport,
};
use open_gpui::{App, Context, Window};

use super::{CanvasDataSource, GraphCanvas};

impl<S: CanvasDataSource + 'static> GraphCanvas<S> {
    /// Sets the camera immediately and interrupts any running transition.
    pub fn set_viewport(&mut self, viewport: ViewportTransform, cx: &mut Context<Self>) {
        if viewport.is_valid() {
            self.session
                .borrow_mut()
                .set_viewport(&mut self.view.borrow_mut(), viewport);
            cx.notify();
        }
    }

    /// Fits all visible nodes or the selected nodes inside the canvas viewport.
    pub fn fit_view(&mut self, only_selected: bool, cx: &mut Context<Self>) -> bool {
        let target = self.fit_view_target(only_selected, cx);
        self.apply_camera_target(target, self.default_transition, cx)
    }

    pub(crate) fn fit_view_on_first_frame(&mut self, cx: &mut Context<Self>) -> bool {
        let target = self.fit_view_target(false, cx);
        self.apply_camera_target(target, None, cx)
    }

    pub fn fit_view_animated(
        &mut self,
        only_selected: bool,
        transition: ViewportTransition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let target = self.fit_view_target(only_selected, cx);
        let fitted = self.apply_camera_target(target, Some(transition), cx);
        self.schedule_tick(window, cx);
        fitted
    }

    /// Fits the viewport onto the specified nodes, optionally selecting them.
    pub fn focus_nodes(&mut self, nodes: &[NodeId], select: bool, cx: &mut Context<Self>) -> bool {
        let padding = self.session.borrow().bindings().fit_view_padding_px;
        self.focus_many(nodes, select, padding, self.default_transition, cx)
    }

    pub fn focus_nodes_animated(
        &mut self,
        nodes: &[NodeId],
        select: bool,
        padding_px: f32,
        transition: ViewportTransition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let fitted = self.focus_many(nodes, select, padding_px, Some(transition), cx);
        self.schedule_tick(window, cx);
        fitted
    }

    /// Animates to the node at a readable zoom, zooming out if its bounds need more room.
    /// Selects the node when policy permits.
    pub fn focus_node_animated(
        &mut self,
        node: NodeId,
        padding_px: f32,
        transition: ViewportTransition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let focused = self.focus_one(node, true, Some(padding_px), Some(transition), cx);
        self.schedule_tick(window, cx);
        focused
    }

    /// Centers the camera on a node, raising very small zooms to 0.85, and optionally selects it.
    pub fn focus_node(&mut self, node: NodeId, select: bool, cx: &mut Context<Self>) -> bool {
        self.focus_one(node, select, None, self.default_transition, cx)
    }

    fn focus_one(
        &mut self,
        node: NodeId,
        select: bool,
        padding: Option<f32>,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> bool {
        let target = self.focus_node_target(node, padding, cx);
        if !self.apply_camera_target(target, transition, cx) {
            return false;
        }
        let source = self.source.read(cx);
        if select
            && source
                .node(node)
                .is_some_and(|node| source.policy().node_selectable(&node))
        {
            let mut view = self.view.borrow_mut();
            view.selection.select_node(node, SelectionMode::Replace);
            view.bring_to_front(node);
            cx.notify();
        }
        true
    }

    pub fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        let target = self.zoom_step_target(factor);
        self.apply_camera_target(target, self.default_transition, cx);
    }

    pub fn zoom_by_animated(
        &mut self,
        factor: f32,
        transition: ViewportTransition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.zoom_step_target(factor);
        self.apply_camera_target(target, Some(transition), cx);
        self.schedule_tick(window, cx);
    }

    /// Resets zoom to 1.0 while keeping the canvas viewport center pinned.
    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        let target = self.zoom_target(1.0);
        self.apply_camera_target(target, self.default_transition, cx);
    }

    /// Pans immediately so `canvas_point` sits at the center of the viewport.
    pub fn center_on_canvas_point(&mut self, canvas_point: CanvasPoint, cx: &mut Context<Self>) {
        let constraints = self.session.borrow().controller().constraints;
        let target = centered_viewport(canvas_point, self.viewport_size(), self.viewport().zoom)
            .and_then(|target| constrain_viewport(target, constraints));
        if let Some(target) = target {
            let effects = self
                .session
                .borrow_mut()
                .set_viewport(&mut self.view.borrow_mut(), target);
            if effects.needs_redraw {
                cx.notify();
            }
        }
    }

    fn fit_view_target(&self, selected: bool, cx: &App) -> Option<ViewportTransform> {
        let bounds = self
            .view
            .borrow()
            .content_bounds(self.source.read(cx), selected)?;
        self.fit_target(bounds, self.session.borrow().bindings().fit_view_padding_px)
    }

    fn focus_node_target(
        &self,
        node: NodeId,
        padding: Option<f32>,
        cx: &App,
    ) -> Option<ViewportTransform> {
        let bounds = self
            .view
            .borrow()
            .bounds_for_nodes(self.source.read(cx), &[node])?;
        let cfg = self.session.borrow().controller().config;
        if [cfg.min_zoom, cfg.max_zoom]
            .into_iter()
            .any(|limit| !limit.is_finite() || limit <= 0.0)
        {
            return None;
        }
        let mut zoom = self.viewport().zoom.max(0.85).clamp(
            cfg.min_zoom.min(cfg.max_zoom),
            cfg.min_zoom.max(cfg.max_zoom),
        );
        if let Some(padding) = padding {
            zoom = zoom.min(self.fit_target(bounds, padding)?.zoom);
        }
        centered_viewport(bounds.center()?, self.viewport_size(), zoom)
    }

    fn focus_many(
        &mut self,
        nodes: &[NodeId],
        select: bool,
        padding: f32,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> bool {
        let bounds = self
            .view
            .borrow()
            .bounds_for_nodes(self.source.read(cx), nodes);
        let target = bounds.and_then(|bounds| self.fit_target(bounds, padding));
        if !self.apply_camera_target(target, transition, cx) {
            return false;
        }
        if select {
            let source = self.source.read(cx);
            let policy = source.policy();
            let mut view = self.view.borrow_mut();
            view.selection.clear();
            for &id in nodes {
                if source
                    .node(id)
                    .is_some_and(|node| policy.node_selectable(&node))
                {
                    view.selection.nodes.insert(id);
                    view.bring_to_front(id);
                }
            }
            cx.notify();
        }
        true
    }

    fn fit_target(&self, bounds: CanvasRect, padding: f32) -> Option<ViewportTransform> {
        let session = self.session.borrow();
        let cfg = session.controller().config;
        fit_viewport(
            bounds,
            self.viewport_size(),
            padding,
            cfg.min_zoom,
            cfg.max_zoom,
        )
    }

    fn zoom_target(&self, zoom: f32) -> Option<ViewportTransform> {
        let size = self.viewport_size();
        let center = if size.is_positive_finite() {
            ViewPoint::new(size.width * 0.5, size.height * 0.5)
        } else {
            ViewPoint::default()
        };
        let session = self.session.borrow();
        let ctrl = session.controller();
        zoom_viewport(
            self.viewport(),
            center,
            zoom,
            ctrl.config.min_zoom,
            ctrl.config.max_zoom,
            ctrl.constraints,
        )
    }

    fn zoom_step_target(&self, factor: f32) -> Option<ViewportTransform> {
        let target = self.session.borrow().viewport_animator().target();
        let zoom = target.map_or_else(|| self.viewport().zoom, |target| target.zoom);
        self.zoom_target(zoom * factor)
    }

    fn apply_camera_target(
        &mut self,
        target: Option<ViewportTransform>,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = target else { return false };
        let constraints = self.session.borrow().controller().constraints;
        let Some(target) = constrain_viewport(target, constraints) else {
            return false;
        };
        let effects = self.session.borrow_mut().animate_viewport_to(
            &mut self.view.borrow_mut(),
            target,
            transition.unwrap_or(ViewportTransition::INSTANT),
        );
        if effects.needs_redraw {
            if let Some(scheduled_at) = &mut self.scheduled_tick {
                *scheduled_at = cx.background_executor().now();
            }
            cx.notify();
        }
        true
    }
}

fn centered_viewport(center: CanvasPoint, size: ViewSize, zoom: f32) -> Option<ViewportTransform> {
    if !center.is_finite() || !size.is_positive_finite() {
        return None;
    }
    ViewportTransform::new(
        CanvasPoint::new(
            size.width * 0.5 / zoom - center.x,
            size.height * 0.5 / zoom - center.y,
        ),
        zoom,
    )
}
