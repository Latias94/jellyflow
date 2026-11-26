use std::cell::{Cell, RefCell};
use std::rc::Rc;

use jellyflow::{
    AlignmentAxis, CanvasController, CanvasPoint, CanvasSize, CanvasView, EdgeEndpoint, EdgeId,
    GraphSource, HandlePosition, InteractionPresentation, NodeId, PortId, ResizeHandle, ViewPoint,
    ViewRect, ViewSize, ViewportTransform,
};
use open_gpui::{
    AnyElement, App, Bounds, CursorStyle, DispatchPhase, Element, ElementId, Entity,
    GlobalElementId, HitboxBehavior, Hsla, InspectorElementId, InteractiveElement, IntoElement,
    LayoutId, MouseButton, MouseExitEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Path,
    Pixels, PointerCancelEvent, Styled, WeakEntity, Window, canvas, div, fill, outline, point, px,
    size,
};

use crate::canvas::{CanvasDataSource, EdgeStyleResolver, GraphCanvas};
use crate::edge::{
    EdgeMarker, EdgePathCache, EdgeStrokePattern, EdgeVisualStyle, GridPathCache,
    build_edge_stroke, build_target_marker, project_point, scaled_marker_size,
};
use crate::layout_cache::SceneGeometryBridge;
use crate::theme::GraphTheme;

#[derive(Default)]
pub(crate) struct FrameSceneState {
    pub presentation: InteractionPresentation,
    pub elevated_edges: Vec<(Path, Option<Path>, Hsla)>,
}

/// Post-nodes prepaint barrier element that flushes measured node/port bounds into `CanvasView`
/// during `prepaint` (right after all nodes finish prepainting and BEFORE `paint` begins).
///
/// This completely eliminates `entity.update` inside `paint`, avoids mid-paint `flush_effects()`,
/// and guarantees both `underlay`, `overlay`, and `MiniMap` paint from identical post-flush
/// geometry.
pub(crate) struct GeometryFlushElement<S: CanvasDataSource + 'static> {
    pub source: Entity<S>,
    pub view: Rc<RefCell<CanvasView>>,
    pub controller: Rc<RefCell<CanvasController>>,
    pub bridge: SceneGeometryBridge,
    pub frame_scene: Rc<RefCell<FrameSceneState>>,
    pub fit_on_first_frame: Rc<Cell<bool>>,
    pub has_edge_chrome: bool,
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
        let bounds_initialized = self.bridge.take_scene_bounds_initialized();
        let selected_size_changed = selected_prev
            .into_iter()
            .any(|(id, prev)| view.node_size(id) != prev);
        let pres = self.controller.borrow().presentation(src, &view);
        {
            let mut scene = self.frame_scene.borrow_mut();
            scene.presentation = pres;
            scene.elevated_edges.clear();
        }
        drop(view);

        if self.fit_on_first_frame.get() && (flushed || bounds_initialized) {
            self.fit_on_first_frame.set(false);
            let weak = self.canvas_weak.clone();
            window.on_next_frame(move |_, cx| {
                if let Some(e) = weak.upgrade() {
                    e.update(cx, |this, cx| {
                        this.fit_view(false, cx);
                    });
                }
            });
        } else if bounds_initialized
            || origin_size_changed
            || selected_size_changed
            || (flushed && self.has_edge_chrome)
        {
            // Schedule 1 follow-up frame when scene bounds initialize on Frame 1 or measured
            // sizes settle so labels, handles, non-zero origins, and culling reflect exact bounds.
            let weak = self.canvas_weak.clone();
            window.on_next_frame(move |_, cx| {
                if let Some(e) = weak.upgrade() {
                    e.update(cx, |_, cx| cx.notify());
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
                let (minor, major) =
                    grid_cache
                        .borrow_mut()
                        .get_or_build(vp, grid, vp_transform, bounds.origin);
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

/// Renders resting edges between backdrop (`z_index < 0`) group frames and foreground (`z_index >= 0`)
/// nodes, elevating selected/hovered edges into `frame_scene.elevated_edges`.
///
/// Stationary edges stay hot in `EdgePathCache` even while a subset of nodes is actively dragged.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_edge_layer<S: CanvasDataSource + 'static>(
    source: Entity<S>,
    view: Rc<RefCell<CanvasView>>,
    frame_scene: Rc<RefCell<FrameSceneState>>,
    edge_cache: Rc<RefCell<EdgePathCache>>,
    edge_style_resolver: Option<EdgeStyleResolver<S>>,
    theme: GraphTheme,
) -> AnyElement {
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, cx| {
            let vp_transform = view.borrow().viewport;
            let src = source.read(cx);
            let mut view_mut = view.borrow_mut();
            let mut scene = frame_scene.borrow_mut();
            scene.elevated_edges.clear();
            let pres = scene.presentation.clone();

            let view_rect = ViewRect::new(
                ViewPoint::default(),
                ViewSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32()),
            );
            let dragging_opt = (!pres.dragging_nodes.is_empty()).then_some(&pres.dragging_nodes);
            let hidden_reconnecting = pres
                .connection_preview
                .as_ref()
                .and_then(|p| p.reconnecting_edge);

            let edge_ids = view_mut.visible_edge_ids(src, view_rect, dragging_opt);
            let mut cache = edge_cache.borrow_mut();
            let mut resting_to_paint = Vec::with_capacity(edge_ids.len());

            for edge_id in edge_ids {
                if Some(edge_id) == hidden_reconnecting {
                    continue;
                }
                let Some(edge_facts) = src.edge(edge_id) else {
                    continue;
                };
                // Only dynamically resolve & rebuild paths for actively bent edges or edges
                // attached to moving nodes; stationary edges hit `EdgePathCache` in O(1)!
                let dynamic_route = if let Some(bend) = pres.bending_edge
                    && bend.edge == edge_id
                {
                    view_mut.resolve_edge_with_route(src, &edge_facts, bend.route)
                } else {
                    view_mut.resolve_edge_if_moved(
                        src,
                        &edge_facts,
                        &pres.dragging_nodes,
                        pres.drag_delta,
                    )
                };
                let is_dynamic = dynamic_route.is_some();
                let Some(route) = dynamic_route
                    .as_ref()
                    .or_else(|| view_mut.edge_route(edge_id))
                else {
                    continue;
                };

                let selected = view_mut.selection.edges.contains(&edge_id);
                let hovered = pres.hovered_edge == Some(edge_id);
                let elevate = selected || hovered;

                let style = if let Some(resolve) = &edge_style_resolver {
                    resolve(edge_id, src, selected, hovered)
                } else {
                    let color = if selected {
                        theme.edge_selected
                    } else if hovered {
                        theme.edge_hover
                    } else {
                        theme.edge_default
                    };
                    let width = if elevate {
                        theme.edge_width + 0.75
                    } else {
                        theme.edge_width
                    };
                    EdgeVisualStyle::solid(color, width).with_target_marker(EdgeMarker::Arrow)
                };

                let backoff_px = if elevate {
                    0.0
                } else {
                    target_border_backoff_px(src, &view_mut, edge_facts.to, vp_transform.zoom)
                };

                let built = if is_dynamic {
                    build_edge_stroke(&route.path, style, vp_transform, bounds.origin).map(
                        |stroke| {
                            let marker = build_target_marker(
                                &route.path,
                                style.target_marker,
                                scaled_marker_size(style.width, vp_transform.zoom),
                                backoff_px,
                                vp_transform,
                                bounds.origin,
                            );
                            (stroke, marker)
                        },
                    )
                } else {
                    cache.get_or_build(
                        edge_id,
                        &route.path,
                        style,
                        backoff_px,
                        vp_transform,
                        bounds.origin,
                    )
                };

                if let Some((stroke_path, marker_path)) = built {
                    if elevate {
                        scene
                            .elevated_edges
                            .push((stroke_path, marker_path, style.color));
                    } else {
                        resting_to_paint.push((stroke_path, marker_path, style.color));
                    }
                }
            }
            drop(cache);
            drop(scene);
            drop(view_mut);

            for (stroke_path, marker_path, color) in resting_to_paint {
                window.paint_path(stroke_path, color);
                if let Some(marker) = marker_path {
                    window.paint_path(marker, color);
                }
            }
        },
    )
    .size_full()
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Renders the overlay canvas: paints `EdgeAboveNodes`, post-flush alignment guides (drag &
/// resize), marquee selection box, active connection preview wire with arrowhead, and registers
/// Capture-phase active drag + hitbox-gated Bubble hover + MouseExit + PointerCancel listeners.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_overlay<S: CanvasDataSource + 'static>(
    canvas_weak: WeakEntity<GraphCanvas<S>>,
    controller: Rc<RefCell<CanvasController>>,
    captured_button: Rc<Cell<Option<MouseButton>>>,
    pending_right_click: Rc<Cell<Option<ViewPoint>>>,
    frame_scene: Rc<RefCell<FrameSceneState>>,
    view: Rc<RefCell<CanvasView>>,
    theme: GraphTheme,
) -> AnyElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _cx| {
            let move_entity = canvas_weak.clone();
            let move_ctrl = Rc::clone(&controller);
            let move_pending_right = Rc::clone(&pending_right_click);
            let move_hitbox = hitbox.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                let is_active = !move_ctrl.borrow().is_idle() || move_pending_right.get().is_some();
                if is_active {
                    if phase == DispatchPhase::Capture
                        && let Some(entity) = move_entity.upgrade()
                    {
                        if move_ctrl.borrow().is_pointer_captured()
                            || move_pending_right.get().is_some()
                        {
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
                    } else if (move_ctrl.borrow().hovered_port().is_some()
                        || move_ctrl.borrow().hovered_edge().is_some())
                        && let Some(entity) = move_entity.upgrade()
                    {
                        entity.update(cx, |this, cx| {
                            this.handle_pointer_leave(cx);
                        });
                    }
                }
            });

            let exit_entity = canvas_weak.clone();
            let exit_ctrl = Rc::clone(&controller);
            window.on_mouse_event(move |_ev: &MouseExitEvent, phase, _window, cx| {
                if phase == DispatchPhase::Bubble
                    && (exit_ctrl.borrow().hovered_port().is_some()
                        || exit_ctrl.borrow().hovered_edge().is_some())
                    && let Some(entity) = exit_entity.upgrade()
                {
                    entity.update(cx, |this, cx| {
                        this.handle_pointer_leave(cx);
                    });
                }
            });

            let up_entity = canvas_weak.clone();
            let up_ctrl = Rc::clone(&controller);
            let up_btn = Rc::clone(&captured_button);
            let up_pending_right = Rc::clone(&pending_right_click);
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                let captured =
                    up_ctrl.borrow().is_pointer_captured() || up_pending_right.get().is_some();
                let matches_button = up_btn.get().is_none_or(|b| b == ev.button);
                if captured
                    && matches_button
                    && phase == DispatchPhase::Capture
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
                    && let Some(entity) = cancel_entity.upgrade()
                {
                    entity.update(cx, |this, cx| {
                        this.handle_pointer_cancel(window, cx);
                    });
                }
            });

            let vp = view.borrow().viewport;
            let scene = frame_scene.borrow();

            // EdgeAboveNodes: selected & hovered edges cleanly above nodes
            for (stroke_path, marker_path, color) in &scene.elevated_edges {
                window.paint_path(stroke_path.clone(), *color);
                if let Some(marker) = marker_path {
                    window.paint_path(marker.clone(), *color);
                }
            }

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
                let (color, pattern) = match preview.valid {
                    Some(true) => (theme.edge_preview_valid, EdgeStrokePattern::Solid),
                    Some(false) => (theme.edge_preview_invalid, EdgeStrokePattern::Dashed),
                    None => (theme.edge_preview_neutral, EdgeStrokePattern::Dashed),
                };
                let style = EdgeVisualStyle::solid(color, theme.edge_width + 0.5)
                    .with_pattern(pattern)
                    .with_target_marker(EdgeMarker::Arrow);
                if let Some(stroke) = build_edge_stroke(path, style, vp, bounds.origin) {
                    window.paint_path(stroke, color);
                }
                if let Some(marker) = build_target_marker(
                    path,
                    EdgeMarker::Arrow,
                    scaled_marker_size(style.width, vp.zoom),
                    0.0,
                    vp,
                    bounds.origin,
                ) {
                    window.paint_path(marker, color);
                }
            }
        },
    )
    .size_full()
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Renders pill badges at edge midpoints (offset upward when a bend handle occupies the midpoint).
pub(crate) fn render_edge_labels(
    labels: Vec<(String, ViewPoint, bool, bool)>,
    theme: GraphTheme,
) -> Vec<AnyElement> {
    labels
        .into_iter()
        .map(|(text, screen, selected, has_bend_handle)| {
            let y_offset = if has_bend_handle { 28.0 } else { 10.0 };
            div()
                .absolute()
                .left(px(screen.x))
                .top(px(screen.y - y_offset))
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(999.0))
                .bg(theme.edge_label_bg)
                .border_1()
                .border_color(if selected {
                    theme.edge_selected
                } else {
                    theme.edge_label_border
                })
                .text_xs()
                .text_color(theme.edge_label_text)
                .child(text)
                .into_any_element()
        })
        .collect()
}

/// Renders zoom-invariant screen-space 4-corner resize handles for selected resizable nodes.
pub(crate) fn render_resize_handles<S: CanvasDataSource + 'static>(
    specs: Vec<(NodeId, ResizeHandle, ViewPoint)>,
    theme: GraphTheme,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
) -> Vec<AnyElement> {
    specs
        .into_iter()
        .map(|(node_id, handle, screen)| {
            let cursor = match handle {
                ResizeHandle::TopLeft | ResizeHandle::BottomRight => {
                    CursorStyle::ResizeUpLeftDownRight
                }
                ResizeHandle::TopRight | ResizeHandle::BottomLeft => {
                    CursorStyle::ResizeUpRightDownLeft
                }
                ResizeHandle::Right => CursorStyle::ResizeLeftRight,
                ResizeHandle::Bottom => CursorStyle::ResizeUpDown,
            };
            let weak = canvas_weak.clone();
            div()
                .absolute()
                .left(px(screen.x - 7.0))
                .top(px(screen.y - 7.0))
                .size(px(14.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor(cursor)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    let win_ev = ev.window_event();
                    cx.stop_propagation();
                    if let Some(canvas) = weak.upgrade() {
                        canvas.update(cx, |this, cx| {
                            this.handle_resize_handle_mouse_down(
                                node_id,
                                handle,
                                win_ev.position,
                                window,
                                cx,
                            );
                        });
                    }
                })
                .child(
                    div()
                        .size(px(8.0))
                        .rounded(px(2.0))
                        .bg(theme.node_bg)
                        .border_2()
                        .border_color(theme.node_selected_border),
                )
                .into_any_element()
        })
        .collect()
}

/// Renders floating endpoint reconnect grab knobs on selected edges.
pub(crate) fn render_reconnect_knobs<S: CanvasDataSource + 'static>(
    knobs: Vec<(EdgeId, EdgeEndpoint, ViewPoint)>,
    theme: GraphTheme,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
) -> Vec<AnyElement> {
    knobs
        .into_iter()
        .map(|(edge_id, endpoint, screen)| {
            let knob_weak = canvas_weak.clone();
            div()
                .absolute()
                .left(px(screen.x - 8.0))
                .top(px(screen.y - 8.0))
                .size(px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::OpenHand)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    let win_ev = ev.window_event();
                    cx.stop_propagation();
                    if let Some(canvas) = knob_weak.upgrade() {
                        canvas.update(cx, |this, cx| {
                            this.handle_edge_reconnect_mouse_down(
                                edge_id,
                                endpoint,
                                win_ev.position,
                                window,
                                cx,
                            );
                        });
                    }
                })
                .child(
                    div()
                        .size(px(10.0))
                        .rounded(px(999.0))
                        .bg(theme.node_bg)
                        .border_2()
                        .border_color(theme.edge_selected),
                )
                .into_any_element()
        })
        .collect()
}

/// Renders floating midpoint bend handles on selected `Orthogonal` / `SmoothStep` edges.
/// Dragging shifts `EdgeRoute::center`; double-clicking resets to automatic routing (`center: None`).
pub(crate) fn render_edge_bend_handles<S: CanvasDataSource + 'static>(
    handles: Vec<(EdgeId, ViewPoint, bool)>,
    theme: GraphTheme,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
) -> Vec<AnyElement> {
    handles
        .into_iter()
        .map(|(edge_id, screen, has_custom_center)| {
            let weak = canvas_weak.clone();
            div()
                .absolute()
                .left(px(screen.x - 8.0))
                .top(px(screen.y - 8.0))
                .size(px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::OpenHand)
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    let win_ev = ev.window_event();
                    cx.stop_propagation();
                    if let Some(canvas) = weak.upgrade() {
                        canvas.update(cx, |this, cx| {
                            if win_ev.click_count >= 2 {
                                this.reset_edge_bend(edge_id, cx);
                            } else {
                                this.handle_edge_bend_mouse_down(
                                    edge_id,
                                    win_ev.position,
                                    window,
                                    cx,
                                );
                            }
                        });
                    }
                })
                .child(
                    div()
                        .size(px(9.0))
                        .rounded(px(2.5))
                        .bg(if has_custom_center {
                            theme.edge_selected
                        } else {
                            theme.node_bg
                        })
                        .border_2()
                        .border_color(theme.edge_selected),
                )
                .into_any_element()
        })
        .collect()
}

/// Renders a compact floating badge explaining why a snapped candidate connection was rejected.
pub(crate) fn render_rejection_badge(
    presentation: &InteractionPresentation,
    viewport: ViewportTransform,
    theme: GraphTheme,
) -> Option<AnyElement> {
    let preview = presentation.connection_preview.as_ref()?;
    if preview.valid != Some(false) {
        return None;
    }
    let reason = preview.rejection.as_ref()?.to_string();
    let screen = viewport.screen_point_for_canvas(preview.cursor_canvas)?;
    Some(
        div()
            .absolute()
            .left(px(screen.x + 14.0))
            .top(px((screen.y - 26.0).max(6.0)))
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(6.0))
            .bg(theme.node_header_bg.opacity(0.96))
            .border_1()
            .border_color(theme.edge_preview_invalid)
            .text_xs()
            .text_color(theme.edge_preview_invalid)
            .child(reason)
            .into_any_element(),
    )
}

/// Computes how many screen pixels an incoming target marker should back off along the edge
/// tangent so it clears the opaque border of a node card when the port handle sits inset inside
/// card padding. Returns `0.0` for border-docked or overhanging ports.
fn target_border_backoff_px<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    target_port: PortId,
    zoom: f32,
) -> f32 {
    let Some(geom) = view.port_geometry(target_port) else {
        return 0.0;
    };
    let Some(node_rect) = view.node_rect(source, geom.node) else {
        return 0.0;
    };
    let r = geom.rect_in_node;
    let inset_canvas = match geom.anchor.position {
        HandlePosition::Left => r.origin.x.max(0.0),
        HandlePosition::Right => (node_rect.size.width - (r.origin.x + r.size.width)).max(0.0),
        HandlePosition::Top => r.origin.y.max(0.0),
        HandlePosition::Bottom => (node_rect.size.height - (r.origin.y + r.size.height)).max(0.0),
    };
    if inset_canvas > 0.5 {
        inset_canvas * zoom + 1.5
    } else {
        0.0
    }
}
