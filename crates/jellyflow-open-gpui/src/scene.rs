use std::cell::{Cell, RefCell};
use std::rc::Rc;

use jellyflow::{
    AlignmentAxis, CanvasInputSession, CanvasPoint, CanvasSize, CanvasView, EdgePaintPlan,
    EdgePathRef, InteractionPresentation, NodeId,
};
use open_gpui::{
    AnyElement, App, Bounds, DispatchPhase, Element, ElementId, Entity, GlobalElementId,
    HitboxBehavior, InspectorElementId, IntoElement, LayoutId, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PointerCancelEvent, PointerCaptureHandle, Styled, WeakEntity, Window,
    canvas, fill, outline, point, px, size,
};

use crate::canvas::{CanvasDataSource, ConnectionStyleResolver, EdgeStyleResolver, GraphCanvas};
use crate::edge::{
    EdgeMarker, EdgePathCache, EdgeStrokePattern, EdgeVisualStyle, GridPathCache,
    build_edge_stroke, build_target_marker, project_point, scaled_marker_size,
};
use crate::layout_cache::{SceneGeometryBridge, measured_size_changed};
use crate::theme::GraphTheme;

#[derive(Default)]
pub(crate) struct FrameSceneState {
    pub presentation: InteractionPresentation,
    pub edge_paint_plan: EdgePaintPlan,
}

/// Flushes measured node and port bounds after node prepaint so both edge layers, the overlay,
/// and the minimap paint from the same frame's geometry.
pub(crate) struct GeometryFlushElement<S: CanvasDataSource + 'static> {
    pub source: Entity<S>,
    pub view: Rc<RefCell<CanvasView>>,
    pub session: Rc<RefCell<CanvasInputSession>>,
    pub bridge: SceneGeometryBridge,
    pub frame_scene: Rc<RefCell<FrameSceneState>>,
    pub fit_on_first_frame: Rc<Cell<bool>>,
    pub has_element_chrome: bool,
    pub canvas_weak: WeakEntity<GraphCanvas<S>>,
}

impl<S: CanvasDataSource + 'static> Element for GeometryFlushElement<S> {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (
            window.request_layout(open_gpui::Style::default(), [], cx),
            (),
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let src = self.source.read(cx);
        let mut view = self.view.borrow_mut();
        let selected_prev: Vec<(NodeId, Option<CanvasSize>)> = view
            .selection
            .nodes
            .iter()
            .copied()
            .map(|id| (id, view.node_size(id)))
            .collect();
        let (flushed, origin_size_changed) = self.bridge.flush_into_view(src, &mut view);
        let scene_size_changed = self.bridge.scene_size_changed_since_render();
        let selected_size_changed = selected_prev
            .into_iter()
            .any(|(id, prev)| measured_size_changed(prev, view.node_size(id)));
        let viewport_size = self.bridge.viewport_size();
        let presentation = self.session.borrow().controller().presentation(src, &view);
        let edge_paint_plan = view.build_edge_paint_plan(src, viewport_size, &presentation);
        *self.frame_scene.borrow_mut() = FrameSceneState {
            presentation,
            edge_paint_plan,
        };
        drop(view);

        let fit = self.fit_on_first_frame.get() && viewport_size.is_positive_finite();
        if fit {
            self.fit_on_first_frame.set(false);
        }
        if fit
            || scene_size_changed
            || origin_size_changed
            || selected_size_changed
            || (flushed && self.has_element_chrome)
        {
            let weak = self.canvas_weak.clone();
            window.on_next_frame(move |_, cx| {
                if let Some(e) = weak.upgrade() {
                    e.update(cx, |this, cx| {
                        if !fit || !this.fit_view_on_first_frame(cx) {
                            cx.notify();
                        }
                    });
                }
            });
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

/// Renders the background grid layer and records `ElementGeometry` during `prepaint`.
/// Placed behind backdrop (`z_index < 0`) group frames and resting edges.
pub(crate) fn render_grid_layer(
    view: Rc<RefCell<CanvasView>>,
    bridge: SceneGeometryBridge,
    grid_cache: Rc<RefCell<GridPathCache>>,
    theme: GraphTheme,
) -> AnyElement {
    canvas(
        move |bounds, window, _cx| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            bridge.set_scene_geometry(bounds, hitbox.geometry());
            bounds
        },
        move |bounds, _, window, _cx| {
            let vp_transform = view.borrow().viewport;
            if let Some(grid) = theme.grid_size {
                let vp = CanvasSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32());
                let (minor, major) = grid_cache.borrow_mut().get_or_build(
                    vp,
                    grid,
                    vp_transform,
                    bounds.origin,
                    theme.background_variant,
                );
                if let Some(path) = minor {
                    window.paint_path(path, theme.grid_minor);
                }
                if let Some(path) = major {
                    window.paint_path(path, theme.grid_major);
                }
            }
        },
    )
    .size_full()
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Paints either the resting edges between node layers or the elevated edges above the nodes.
pub(crate) fn render_edge_layer<S: CanvasDataSource + 'static>(
    source: Entity<S>,
    view: Rc<RefCell<CanvasView>>,
    frame_scene: Rc<RefCell<FrameSceneState>>,
    edge_cache: Rc<RefCell<EdgePathCache>>,
    edge_style_resolver: Option<EdgeStyleResolver<S>>,
    theme: GraphTheme,
    elevated: bool,
) -> AnyElement {
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, cx| {
            let view = view.borrow();
            let viewport = view.viewport;
            let src = source.read(cx);
            let scene = frame_scene.borrow();
            let edges = if elevated {
                &scene.edge_paint_plan.elevated_edges
            } else {
                &scene.edge_paint_plan.resting_edges
            };
            let mut cache = edge_cache.borrow_mut();
            for item in edges {
                let Some(path) = item.path.path(&view) else {
                    continue;
                };
                let style = if let Some(resolve) = &edge_style_resolver {
                    resolve(item.edge, src, item.selected, item.hovered)
                } else {
                    let color = if item.selected {
                        theme.edge_selected
                    } else if item.hovered {
                        theme.edge_hover
                    } else {
                        theme.edge_default
                    };
                    let width = if elevated {
                        theme.edge_width + 0.75
                    } else {
                        theme.edge_width
                    };
                    EdgeVisualStyle::solid(color, width).with_target_marker(EdgeMarker::Arrow)
                };

                let backoff = item.target_marker_backoff_px;
                let built = match &item.path {
                    EdgePathRef::Cached(_) => {
                        cache.get_or_build(item.edge, path, style, backoff, viewport, bounds.origin)
                    }
                    EdgePathRef::Dynamic(_) => {
                        build_edge_stroke(path, style, viewport, bounds.origin).map(|stroke| {
                            let marker = build_target_marker(
                                path,
                                style.target_marker,
                                scaled_marker_size(style.width, viewport.zoom),
                                backoff,
                                viewport,
                                bounds.origin,
                            );
                            (stroke, marker)
                        })
                    }
                };
                if let Some((stroke, marker)) = built {
                    window.paint_path(stroke, style.color);
                    if let Some(marker) = marker {
                        window.paint_path(marker, style.color);
                    }
                }
            }
        },
    )
    .size_full()
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Paints post-flush guides, the marquee, and the preview wire. Registers capture-phase drag
/// listeners and hitbox-gated hover listeners.
pub(crate) fn render_overlay<S: CanvasDataSource + 'static>(
    canvas_weak: WeakEntity<GraphCanvas<S>>,
    session: Rc<RefCell<CanvasInputSession>>,
    pointer_capture: PointerCaptureHandle,
    frame_scene: Rc<RefCell<FrameSceneState>>,
    view: Rc<RefCell<CanvasView>>,
    theme: GraphTheme,
    connection_style: Option<ConnectionStyleResolver>,
) -> AnyElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _cx| {
            let move_entity = canvas_weak.clone();
            let move_session = Rc::clone(&session);
            let move_hitbox = hitbox.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                let captured = pointer_capture.is_captured(window);
                let in_gesture = {
                    let session = move_session.borrow();
                    session.captured_button().is_some() || !session.controller().is_idle()
                };
                if captured || in_gesture {
                    if phase == DispatchPhase::Capture
                        && let Some(entity) = move_entity.upgrade()
                    {
                        if captured {
                            cx.stop_propagation();
                        }
                        entity.update(cx, |this, cx| {
                            this.handle_pointer_move(ev.position, window, cx);
                        });
                    }
                } else if phase == DispatchPhase::Bubble {
                    if move_hitbox.is_mouse_event_target(window) {
                        if let Some(entity) = move_entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.handle_pointer_move(ev.position, window, cx);
                            });
                        }
                    } else if has_port_or_edge_hover(&move_session)
                        && let Some(entity) = move_entity.upgrade()
                    {
                        entity.update(cx, |this, cx| {
                            this.handle_pointer_leave(cx);
                        });
                    }
                }
            });

            let exit_entity = canvas_weak.clone();
            let exit_session = Rc::clone(&session);
            window.on_mouse_event(move |_ev: &MouseExitEvent, phase, _window, cx| {
                if phase == DispatchPhase::Bubble
                    && has_port_or_edge_hover(&exit_session)
                    && let Some(entity) = exit_entity.upgrade()
                {
                    entity.update(cx, |this, cx| {
                        this.handle_pointer_leave(cx);
                    });
                }
            });

            let up_entity = canvas_weak.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && window.captured_pointer().is_some_and(|capture| {
                        capture.handle() == pointer_capture && capture.button() == ev.button
                    })
                    && let Some(entity) = up_entity.upgrade()
                {
                    cx.stop_propagation();
                    entity.update(cx, |this, cx| {
                        this.handle_pointer_up(ev.button, ev.position, window, cx);
                    });
                }
            });

            let cancel_entity = canvas_weak.clone();
            window.on_pointer_cancel(move |_ev: &PointerCancelEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && session.borrow().captured_button().is_some()
                    && let Some(entity) = cancel_entity.upgrade()
                {
                    entity.update(cx, |this, cx| {
                        this.handle_pointer_cancel(window, cx);
                    });
                }
            });

            let vp = view.borrow().viewport;
            let scene = frame_scene.borrow();

            // Post-flush alignment guides (drag & resize, zero 1-frame lag)
            for guide in &scene.presentation.alignment_guides {
                match guide.axis {
                    AlignmentAxis::Vertical => {
                        if let Some(pt) = project_point(
                            CanvasPoint::new(guide.coordinate, 0.0),
                            vp,
                            bounds.origin,
                        ) {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(pt.x, bounds.origin.y),
                                    size(px(1.0), bounds.size.height),
                                ),
                                theme.guide_line,
                            ));
                        }
                    }
                    AlignmentAxis::Horizontal => {
                        if let Some(pt) = project_point(
                            CanvasPoint::new(0.0, guide.coordinate),
                            vp,
                            bounds.origin,
                        ) {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(bounds.origin.x, pt.y),
                                    size(bounds.size.width, px(1.0)),
                                ),
                                theme.guide_line,
                            ));
                        }
                    }
                }
            }

            // Marquee selection box
            if let Some(rect) = scene.presentation.marquee_rect
                && let Some(max) = rect.checked_max()
                && let (Some(tl), Some(br)) = (
                    project_point(rect.origin, vp, bounds.origin),
                    project_point(max, vp, bounds.origin),
                )
            {
                let marquee_bounds = Bounds::from_corners(tl, br);
                window.paint_quad(fill(marquee_bounds, theme.marquee_fill));
                window.paint_quad(outline(
                    marquee_bounds,
                    theme.marquee_border,
                    open_gpui::BorderStyle::Solid,
                ));
            }

            // Active connection preview wire with directional arrowhead
            if let Some(preview) = &scene.presentation.connection_preview
                && let Some(path) = &preview.path
            {
                let style = if let Some(resolve) = &connection_style {
                    resolve(preview, theme)
                } else {
                    let (color, pattern) = match preview.valid {
                        Some(true) => (theme.edge_preview_valid, EdgeStrokePattern::Solid),
                        Some(false) => (theme.edge_preview_invalid, EdgeStrokePattern::Dashed),
                        None => (theme.edge_preview_neutral, EdgeStrokePattern::Dashed),
                    };
                    EdgeVisualStyle::solid(color, theme.edge_width + 0.5)
                        .with_pattern(pattern)
                        .with_target_marker(EdgeMarker::Arrow)
                };
                if let Some(stroke) = build_edge_stroke(path, style, vp, bounds.origin) {
                    window.paint_path(stroke, style.color);
                }
                if let Some(marker) = build_target_marker(
                    path,
                    style.target_marker,
                    scaled_marker_size(style.width, vp.zoom),
                    0.0,
                    vp,
                    bounds.origin,
                ) {
                    window.paint_path(marker, style.color);
                }
            }
        },
    )
    .size_full()
    .absolute()
    .inset_0()
    .into_any_element()
}

fn has_port_or_edge_hover(session: &RefCell<CanvasInputSession>) -> bool {
    let session = session.borrow();
    let controller = session.controller();
    controller.hovered_port().is_some() || controller.hovered_edge().is_some()
}
