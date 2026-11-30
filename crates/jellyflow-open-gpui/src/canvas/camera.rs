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
        let target = self.focus_nodes_target(nodes, select, padding, cx);
        self.apply_camera_target(target, self.default_transition, cx)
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
        let target = self.focus_nodes_target(nodes, select, padding_px, cx);
        let fitted = self.apply_camera_target(target, Some(transition), cx);
        self.schedule_tick(window, cx);
        fitted
    }

    /// Selects the node when policy permits and animates a fit around its bounds.
    pub fn focus_node_animated(
        &mut self,
        node: NodeId,
        padding_px: f32,
        transition: ViewportTransition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.focus_nodes_animated(&[node], true, padding_px, transition, window, cx)
    }

    /// Centers the camera on a node, raising very small zooms to 0.85, and optionally selects it.
    pub fn focus_node(&mut self, node: NodeId, select: bool, cx: &mut Context<Self>) -> bool {
        let source = self.source.read(cx);
        let Some(center) = self
            .view
            .borrow()
            .node_rect(source, node)
            .and_then(|rect| rect.center())
        else {
            return false;
        };
        if select
            && source
                .node(node)
                .is_some_and(|node| source.policy().node_selectable(&node))
        {
            let mut view = self.view.borrow_mut();
            view.selection.select_node(node, SelectionMode::Replace);
            view.bring_to_front(node);
        }
        let zoom = {
            let session = self.session.borrow();
            let cfg = session.controller().config;
            let lo = cfg.min_zoom.min(cfg.max_zoom);
            let hi = cfg.min_zoom.max(cfg.max_zoom);
            self.viewport().zoom.max(0.85).clamp(lo, hi)
        };
        let target = centered_viewport(center, self.viewport_size(), zoom);
        self.apply_camera_target(target, self.default_transition, cx);
        cx.notify();
        true
    }

    pub fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        let target = self.zoom_target(self.viewport().zoom * factor);
        self.apply_camera_target(target, self.default_transition, cx);
    }

    pub fn zoom_by_animated(
        &mut self,
        factor: f32,
        transition: ViewportTransition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.zoom_target(self.viewport().zoom * factor);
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

    fn focus_nodes_target(
        &self,
        nodes: &[NodeId],
        select: bool,
        padding: f32,
        cx: &mut Context<Self>,
    ) -> Option<ViewportTransform> {
        if nodes.is_empty() {
            return None;
        }
        let bounds = {
            let source = self.source.read(cx);
            let mut view = self.view.borrow_mut();
            if select {
                let policy = source.policy();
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
            }
            view.bounds_for_nodes(source, nodes)
        };
        if select {
            cx.notify();
        }
        self.fit_target(bounds?, padding)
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

    fn apply_camera_target(
        &mut self,
        target: Option<ViewportTransform>,
        transition: Option<ViewportTransition>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = target else { return false };
        let effects = self.session.borrow_mut().animate_viewport_to(
            &mut self.view.borrow_mut(),
            target,
            transition.unwrap_or(ViewportTransition::INSTANT),
        );
        if effects.needs_redraw {
            cx.notify();
        }
        effects.needs_redraw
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
