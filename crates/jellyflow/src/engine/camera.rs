use crate::geometry::include_canvas_rect;
use crate::{
    CanvasEffects, CanvasEvent, CanvasPoint, CanvasRect, ChangeOrigin, GraphSource, NodeId,
    PinchSample, ViewDelta, ViewPoint, ViewRect, ViewSize, ViewportBookmark, ViewportConstraints,
    ViewportTransform, ViewportTransition, WheelMode, WheelSample, fit_viewport, pan_viewport,
    zoom_viewport,
};

use super::CanvasEngine;

impl CanvasEngine {
    #[must_use]
    pub const fn viewport(&self) -> ViewportTransform {
        self.view.viewport
    }

    #[must_use]
    pub fn viewport_destination(&self) -> ViewportTransform {
        self.animator.target().unwrap_or(self.view.viewport)
    }

    pub fn set_viewport(&mut self, target: ViewportTransform) -> CanvasEffects {
        let effects = self.move_viewport(target, None, ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    pub fn animate_viewport_to(
        &mut self,
        target: ViewportTransform,
        transition: ViewportTransition,
    ) -> CanvasEffects {
        let effects = self.move_viewport(target, Some(transition), ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    pub(super) fn move_viewport(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        let camera = self.profile().camera;
        let Some(target) = camera.constrain(target) else {
            return CanvasEffects::default();
        };
        let before = self.view.viewport;
        let target = match transition.filter(|_| !self.reduce_motion()) {
            Some(transition) => {
                let from = camera.constrain(before).unwrap_or(target);
                self.animator
                    .start(from, target, transition, camera.constraints)
                    .unwrap_or(target)
            }
            None => {
                self.animator.cancel();
                target
            }
        };
        let mut effects = self.update_viewport(target, origin);
        effects.redraw |= self.animator.is_active();
        effects
    }

    pub(super) fn update_viewport(
        &mut self,
        target: ViewportTransform,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        let Some(target) = self.profile().camera.constrain(target) else {
            return CanvasEffects::default();
        };
        if target == self.view.viewport {
            return CanvasEffects::default();
        }
        self.view.viewport = target;
        self.invalidate_frame();
        CanvasEffects {
            events: vec![CanvasEvent::ViewportChanged {
                viewport: target,
                origin,
            }],
            redraw: true,
            ..CanvasEffects::default()
        }
    }

    #[must_use]
    pub fn can_navigate_back(&self) -> bool {
        self.viewport_history.can_go_back()
    }

    #[must_use]
    pub fn can_navigate_forward(&self) -> bool {
        self.viewport_history.can_go_forward()
    }

    pub fn navigate_to(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        let effects = self.navigate(target, transition, ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    pub(super) fn navigate(
        &mut self,
        target: ViewportTransform,
        transition: Option<ViewportTransition>,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        let previous = self.viewport_destination();
        let effects = self.move_viewport(target, transition, origin);
        if !previous.nearly_equals(self.viewport_destination()) {
            self.viewport_history.push(previous);
        }
        effects
    }

    pub fn navigate_back(&mut self, transition: Option<ViewportTransition>) -> CanvasEffects {
        let effects = self.navigate_history(true, transition, ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    pub fn navigate_forward(&mut self, transition: Option<ViewportTransition>) -> CanvasEffects {
        let effects = self.navigate_history(false, transition, ChangeOrigin::Programmatic);
        self.finish_effects(effects)
    }

    pub(super) fn navigate_history(
        &mut self,
        back: bool,
        transition: Option<ViewportTransition>,
        origin: ChangeOrigin,
    ) -> CanvasEffects {
        let current = self.viewport_destination();
        let target = if back {
            self.viewport_history.go_back(current)
        } else {
            self.viewport_history.go_forward(current)
        };
        target.map_or_else(CanvasEffects::default, |target| {
            self.move_viewport(target, transition, origin)
        })
    }

    #[must_use]
    pub fn capture_bookmark(&self, name: impl Into<String>) -> ViewportBookmark {
        ViewportBookmark::new(name, self.view.viewport).with_focus_root(self.view.focus_root())
    }

    pub fn restore_bookmark<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        bookmark: &ViewportBookmark,
        transition: Option<ViewportTransition>,
    ) -> CanvasEffects {
        self.set_focus_root(source, bookmark.focus_root);
        self.navigate_to(bookmark.viewport, transition)
    }

    pub fn fit_view<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync(source);
        self.set_viewport_size(viewport_size);
        let Some(target) = self
            .content_bounds(source)
            .and_then(|bounds| self.fit_target(bounds, viewport_size, padding_px))
        else {
            return false;
        };
        self.navigate(target, transition, ChangeOrigin::Programmatic);
        true
    }

    pub fn fit_nodes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        nodes: &[NodeId],
        viewport_size: ViewSize,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync(source);
        self.set_viewport_size(viewport_size);
        let mut bounds = None;
        for &id in nodes {
            if let Some(rect) = self.live_node_rect(id) {
                include_canvas_rect(&mut bounds, rect);
            }
        }
        let Some(target) =
            bounds.and_then(|bounds| self.fit_target(bounds, viewport_size, padding_px))
        else {
            return false;
        };
        self.navigate(target, transition, ChangeOrigin::Programmatic);
        true
    }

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
        let zoom = self.profile().camera.zoom_range.clamp(zoom);
        let pan = CanvasPoint::new(
            viewport_size.width * 0.5 / zoom - world.x,
            viewport_size.height * 0.5 / zoom - world.y,
        );
        let Some(target) = ViewportTransform::new(pan, zoom)
            .and_then(|target| self.profile().camera.constrain(target))
        else {
            return false;
        };
        self.set_viewport_size(viewport_size);
        self.navigate(target, transition, ChangeOrigin::Programmatic);
        true
    }

    pub fn zoom_by(
        &mut self,
        viewport_size: ViewSize,
        factor: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        if !viewport_size.is_positive_finite() || !factor.is_finite() || factor <= 0.0 {
            return false;
        }
        self.set_viewport_size(viewport_size);
        let center = ViewPoint::new(viewport_size.width * 0.5, viewport_size.height * 0.5);
        let zoom = (f64::from(self.view.viewport.zoom) * f64::from(factor)).clamp(
            f64::from(self.profile().camera.zoom_range.min()),
            f64::from(self.profile().camera.zoom_range.max()),
        ) as f32;
        let Some(target) = self.anchored_zoom(center, zoom) else {
            return false;
        };
        self.move_viewport(target, transition, ChangeOrigin::Programmatic);
        true
    }

    pub(super) fn fit_target(
        &self,
        bounds: CanvasRect,
        size: ViewSize,
        padding_px: f32,
    ) -> Option<ViewportTransform> {
        let camera = self.profile().camera;
        camera.constrain(fit_viewport(
            bounds,
            size,
            padding_px,
            camera.zoom_range.min(),
            camera.zoom_range.max(),
        )?)
    }

    pub(super) fn anchored_zoom(&self, anchor: ViewPoint, zoom: f32) -> Option<ViewportTransform> {
        let camera = self.profile().camera;
        camera.constrain(zoom_viewport(
            self.view.viewport,
            anchor,
            zoom,
            camera.zoom_range.min(),
            camera.zoom_range.max(),
            ViewportConstraints::unconstrained(),
        )?)
    }

    pub(super) fn on_wheel(&mut self, sample: WheelSample) -> CanvasEffects {
        if !sample.delta_px.is_finite() || sample.delta_px.is_zero() || !sample.view_pos.is_finite()
        {
            return CanvasEffects::default();
        }
        self.set_viewport_size(sample.viewport_size);
        let bindings = self.profile().bindings;
        let zoom = match bindings.wheel_mode {
            WheelMode::Zoom => !sample.modifiers.shift,
            WheelMode::Pan => sample.modifiers.secondary || sample.modifiers.control,
        };
        if zoom {
            if !bindings.wheel_zoom_sensitivity.is_finite() || sample.delta_px.y == 0.0 {
                return CanvasEffects::default();
            }
            let exponent =
                f64::from(sample.delta_px.y) * f64::from(bindings.wheel_zoom_sensitivity);
            return self.zoom_from_input(sample.view_pos, exponent.clamp(-4.0, 4.0).exp());
        }
        let delta = if sample.modifiers.shift && sample.delta_px.x.abs() < 0.01 {
            ViewDelta::new(sample.delta_px.y, 0.0)
        } else {
            sample.delta_px
        };
        let Some(target) =
            pan_viewport(self.view.viewport, delta, self.profile().camera.constraints)
        else {
            return CanvasEffects::default();
        };
        let mut effects = self.move_viewport(target, None, ChangeOrigin::User);
        effects.consumed = true;
        effects
    }

    pub(super) fn on_pinch(&mut self, sample: PinchSample) -> CanvasEffects {
        if !sample.scale_factor.is_finite() || sample.scale_factor <= 0.0 {
            return CanvasEffects::default();
        }
        self.set_viewport_size(sample.viewport_size);
        self.zoom_from_input(
            sample.view_pos,
            f64::from(sample.scale_factor.clamp(0.25, 4.0)),
        )
    }

    fn zoom_from_input(&mut self, anchor: ViewPoint, factor: f64) -> CanvasEffects {
        if factor == 1.0 {
            return CanvasEffects::default();
        }
        let range = self.profile().camera.zoom_range;
        let zoom = (f64::from(self.view.viewport.zoom) * factor)
            .clamp(f64::from(range.min()), f64::from(range.max())) as f32;
        let Some(target) = self.anchored_zoom(anchor, zoom) else {
            return CanvasEffects::default();
        };
        let mut effects = self.move_viewport(target, None, ChangeOrigin::User);
        effects.consumed = true;
        effects
    }

    pub(super) fn content_bounds<S: GraphSource + ?Sized>(&self, source: &S) -> Option<CanvasRect> {
        if !self.has_live_geometry() {
            return self.view.content_bounds(source, false);
        }
        let mut bounds = None;
        for &node in self.view.draw_order() {
            if let Some(rect) = self.live_node_rect(node) {
                include_canvas_rect(&mut bounds, rect);
            }
        }
        bounds
    }

    fn has_live_geometry(&self) -> bool {
        self.layout_animator.is_active() || self.controller.has_live_node_geometry()
    }

    pub(super) fn live_node_rect(&self, id: NodeId) -> Option<CanvasRect> {
        let (position, origin, rect) = self.view.visible_node_geometry(id)?;
        let size = self.layout_animator.visual_size(id, rect.size);
        let rect_at = |pos: CanvasPoint| {
            CanvasRect::new(
                CanvasPoint::new(
                    pos.x - size.width * origin.0,
                    pos.y - size.height * origin.1,
                ),
                size,
            )
        };
        let rect = self
            .controller
            .visual_rect(id, rect_at(position))
            .unwrap_or_else(|| rect_at(self.layout_animator.visual_pos(id, position)));
        rect.is_positive_finite().then_some(rect)
    }

    #[must_use]
    pub fn has_visible_nodes(&self, viewport_size: ViewSize) -> bool {
        self.has_visible_at(self.view.viewport, viewport_size)
    }

    fn has_visible_at(&self, viewport: ViewportTransform, viewport_size: ViewSize) -> bool {
        let screen = ViewRect::new(ViewPoint::default(), viewport_size);
        self.view.has_visible_nodes_where(screen, viewport, |node| {
            !self.controller.has_visual_override(node)
                && !self.layout_animator.has_node_override(node)
        }) || screen.to_canvas_rect(viewport).is_some_and(|world| {
            self.controller
                .visual_node_ids()
                .chain(self.layout_animator.visual_node_ids())
                .any(|id| {
                    self.live_node_rect(id).is_some_and(|rect| {
                        rect.left() < world.right()
                            && world.left() < rect.right()
                            && rect.top() < world.bottom()
                            && world.top() < rect.bottom()
                    })
                })
        })
    }

    #[must_use]
    pub fn is_content_offscreen(&self, viewport_size: ViewSize) -> bool {
        self.view.has_effectively_visible_nodes() && !self.has_visible_nodes(viewport_size)
    }

    /// Fits visible content, falling back to the nearest visible card if the fit lands in a gap.
    pub fn back_to_content<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        padding_px: f32,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.sync(source);
        let Some(mut target) = self
            .content_bounds(source)
            .and_then(|bounds| self.fit_target(bounds, viewport_size, padding_px))
        else {
            return false;
        };
        if !self.has_visible_at(target, viewport_size) {
            let screen_center =
                ViewPoint::new(viewport_size.width * 0.5, viewport_size.height * 0.5);
            let Some(center) = screen_center.to_canvas_point(self.view.viewport) else {
                return false;
            };
            let nearest = self
                .view
                .draw_order()
                .iter()
                .filter_map(|&node| {
                    let rect = self.live_node_rect(node)?;
                    let distance = center.distance_to(rect.center()?);
                    Some((distance, node, rect))
                })
                .min_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(&right.1)));
            let Some((_, _, rect)) = nearest else {
                return false;
            };
            let Some(fallback) = self.fit_target(rect, viewport_size, padding_px) else {
                return false;
            };
            target = fallback;
        }
        self.set_viewport_size(viewport_size);
        self.navigate(target, transition, ChangeOrigin::Programmatic);
        true
    }
}
