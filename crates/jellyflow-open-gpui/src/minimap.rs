use std::cell::RefCell;
use std::rc::Rc;

use jellyflow::{CanvasPoint, CanvasRect, CanvasSize, CanvasView, GraphStore, ViewPoint, ViewRect};
use open_gpui::{
    AnyElement, BorderStyle, Bounds, Context, CursorStyle, DispatchPhase, HitboxBehavior,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, PathBuilder, Pixels, Point, PointerCancelEvent, PointerCaptureHandle, Render,
    ScrollWheelIntent, Styled, Subscription, WeakEntity, Window, canvas, div, fill, outline, point,
    px, size,
};

use crate::canvas::{CanvasDataSource, GraphCanvas};
use crate::layout_cache::SceneGeometryBridge;
use crate::scene::FrameSceneState;
use crate::theme::GraphTheme;

/// Corner placement for floating canvas HUD overlays (`MiniMap`, `CanvasControls`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum HudCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

/// Configuration for the built-in or standalone [`MiniMap`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MiniMapConfig {
    pub corner: HudCorner,
    pub size: CanvasSize,
    pub margin_px: f32,
    pub padding_px: f32,
    /// When `true`, clicking or dragging inside the minimap pans the hosting canvas viewport.
    pub interactive: bool,
    /// When `true`, draws a lightweight batched edge overview behind node blocks.
    pub show_edges: bool,
}

impl Default for MiniMapConfig {
    fn default() -> Self {
        Self {
            corner: HudCorner::BottomRight,
            size: CanvasSize::new(184.0, 122.0),
            margin_px: 12.0,
            padding_px: 10.0,
            interactive: true,
            show_edges: true,
        }
    }
}

impl MiniMapConfig {
    #[must_use]
    pub const fn with_corner(mut self, corner: HudCorner) -> Self {
        self.corner = corner;
        self
    }

    #[must_use]
    pub const fn with_size(mut self, width: f32, height: f32) -> Self {
        self.size = CanvasSize::new(width, height);
        self
    }

    #[must_use]
    pub const fn with_interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    #[must_use]
    pub const fn with_edges(mut self, show_edges: bool) -> Self {
        self.show_edges = show_edges;
        self
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct MiniMapDragState {
    active: bool,
    locked_proj: Option<MiniMapProjection>,
    grab_offset: CanvasPoint,
}

/// Standalone Open GPUI MiniMap view that mirrors and pans an existing `GraphCanvas<S>`.
pub struct MiniMap<S: CanvasDataSource + 'static = GraphStore> {
    canvas: WeakEntity<GraphCanvas<S>>,
    config: MiniMapConfig,
    drag_state: Rc<RefCell<MiniMapDragState>>,
    canvas_sub: Option<Subscription>,
    pointer_capture: Option<PointerCaptureHandle>,
}

impl<S: CanvasDataSource + 'static> MiniMap<S> {
    #[must_use]
    pub fn new(canvas: WeakEntity<GraphCanvas<S>>, config: MiniMapConfig) -> Self {
        Self {
            canvas,
            config,
            drag_state: Rc::new(RefCell::new(MiniMapDragState::default())),
            canvas_sub: None,
            pointer_capture: None,
        }
    }
}

impl<S: CanvasDataSource + 'static> Render for MiniMap<S> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(canvas_entity) = self.canvas.upgrade() else {
            return div().into_any_element();
        };
        if self.canvas_sub.is_none() {
            self.canvas_sub = Some(cx.observe(&canvas_entity, |_, _, cx| cx.notify()));
        }
        if self.pointer_capture.is_none() {
            self.pointer_capture = Some(window.new_pointer_capture_handle());
        }
        let canvas_ref = canvas_entity.read(cx);
        let theme = canvas_ref.resolve_theme(window, cx);
        render_minimap_panel(
            canvas_ref.source().clone(),
            canvas_ref.shared_view(),
            canvas_ref.shared_frame_scene(),
            canvas_ref.geometry_bridge(),
            self.canvas.clone(),
            theme,
            self.config,
            Rc::clone(&self.drag_state),
            self.pointer_capture,
        )
    }
}

#[derive(Debug, Clone, Copy)]
struct MiniMapProjection {
    world: CanvasRect,
    scale: f32,
    offset_x: f32,
    offset_y: f32,
}

impl MiniMapProjection {
    fn build(world: CanvasRect, bounds: Bounds<Pixels>, padding: f32) -> Option<Self> {
        if !world.is_positive_finite() {
            return None;
        }
        let inner_w = (bounds.size.width.as_f32() - padding * 2.0).max(8.0);
        let inner_h = (bounds.size.height.as_f32() - padding * 2.0).max(8.0);
        let scale = (inner_w / world.size.width).min(inner_h / world.size.height);
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let content_w = world.size.width * scale;
        let content_h = world.size.height * scale;
        let offset_x = bounds.origin.x.as_f32() + (bounds.size.width.as_f32() - content_w) * 0.5;
        let offset_y = bounds.origin.y.as_f32() + (bounds.size.height.as_f32() - content_h) * 0.5;
        Some(Self {
            world,
            scale,
            offset_x,
            offset_y,
        })
    }

    fn project_point(&self, pt: CanvasPoint) -> Point<Pixels> {
        point(
            px(self.offset_x + (pt.x - self.world.origin.x) * self.scale),
            px(self.offset_y + (pt.y - self.world.origin.y) * self.scale),
        )
    }

    fn project_rect(&self, rect: CanvasRect) -> Bounds<Pixels> {
        let x = self.offset_x + (rect.origin.x - self.world.origin.x) * self.scale;
        let y = self.offset_y + (rect.origin.y - self.world.origin.y) * self.scale;
        let w = (rect.size.width * self.scale).max(2.0);
        let h = (rect.size.height * self.scale).max(2.0);
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    fn unproject_point(&self, window_pos: Point<Pixels>) -> CanvasPoint {
        CanvasPoint::new(
            self.world.origin.x + (window_pos.x.as_f32() - self.offset_x) / self.scale,
            self.world.origin.y + (window_pos.y.as_f32() - self.offset_y) / self.scale,
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_minimap_overlay<S: CanvasDataSource + 'static>(
    source: open_gpui::Entity<S>,
    view: Rc<RefCell<CanvasView>>,
    frame_scene: Rc<RefCell<FrameSceneState>>,
    geometry: SceneGeometryBridge,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
    theme: GraphTheme,
    config: MiniMapConfig,
    drag_state: Rc<RefCell<MiniMapDragState>>,
    pointer_capture: Option<PointerCaptureHandle>,
) -> AnyElement {
    let panel = render_minimap_panel(
        source,
        view,
        frame_scene,
        geometry,
        canvas_weak,
        theme,
        config,
        drag_state,
        pointer_capture,
    );
    position_in_corner(panel, config.corner, config.margin_px)
}

#[allow(clippy::too_many_arguments)]
fn render_minimap_panel<S: CanvasDataSource + 'static>(
    source: open_gpui::Entity<S>,
    view: Rc<RefCell<CanvasView>>,
    frame_scene: Rc<RefCell<FrameSceneState>>,
    geometry: SceneGeometryBridge,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
    theme: GraphTheme,
    config: MiniMapConfig,
    drag_state: Rc<RefCell<MiniMapDragState>>,
    pointer_capture: Option<PointerCaptureHandle>,
) -> AnyElement {
    let w = config.size.width.max(80.0);
    let h = config.size.height.max(60.0);
    let pad = config.padding_px.max(4.0);
    let interactive = config.interactive;
    let show_edges = config.show_edges;
    let map_capture = pointer_capture;

    let map = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            let src = source.read(cx);
            let view_ref = view.borrow();
            let pres = frame_scene.borrow().presentation.clone();
            let vp_size = geometry.viewport_size();
            let visible_canvas = if vp_size.is_positive_finite() {
                ViewRect::new(ViewPoint::default(), vp_size).to_canvas_rect(view_ref.viewport)
            } else {
                None
            };

            // Collect live node rects partitioned into backdrop group frames and foreground nodes.
            let mut backdrop_groups: Vec<(CanvasRect, bool)> = Vec::new();
            let mut live_nodes: Vec<(CanvasRect, bool)> =
                Vec::with_capacity(view_ref.draw_order.len());
            let mut content: Option<CanvasRect> = None;
            for &nid in &view_ref.draw_order {
                let Some(facts) = src.node(nid) else {
                    continue;
                };
                if facts.hidden {
                    continue;
                }
                let Some(mut rect) = view_ref.node_rect(src, nid) else {
                    continue;
                };
                if let Some(resize) = pres.resizing_node
                    && resize.node == nid
                {
                    rect = resize.rect;
                } else if pres.dragging_nodes.contains(&nid) {
                    rect = CanvasRect::new(rect.origin.offset(pres.drag_delta), rect.size);
                }
                content = Some(match content {
                    Some(acc) => acc.union(rect).unwrap_or(acc),
                    None => rect,
                });
                let selected = view_ref.selection.nodes.contains(&nid);
                if facts.z_index < 0 || facts.group {
                    backdrop_groups.push((rect, selected));
                } else {
                    live_nodes.push((rect, selected));
                }
            }

            // Reuse the drag-start projection while actively dragging so the world never runs
            // away underneath the cursor when panning past content bounds.
            let active_locked_proj = {
                let state = drag_state.borrow();
                if state.active {
                    state.locked_proj
                } else {
                    None
                }
            };
            let proj = if let Some(locked) = active_locked_proj {
                locked
            } else {
                let combined = match (content, visible_canvas) {
                    (Some(a), Some(b)) => a.union(b).unwrap_or(a),
                    (Some(a), None) => a,
                    (None, Some(b)) => b,
                    (None, None) => CanvasRect::new(
                        CanvasPoint::new(-200.0, -150.0),
                        CanvasSize::new(400.0, 300.0),
                    ),
                };
                let world = combined.expand(60.0).unwrap_or(combined);
                let Some(built) = MiniMapProjection::build(world, bounds, pad) else {
                    return;
                };
                built
            };

            // Optional lightweight batched edge overview (1 single stroke path).
            let hidden_reconnecting = pres
                .connection_preview
                .as_ref()
                .and_then(|p| p.reconnecting_edge);
            let edge_path = if show_edges {
                let mut builder = PathBuilder::stroke(px(1.0));
                let mut count = 0_usize;
                src.for_each_edge(&mut |edge| {
                    if edge.hidden || Some(edge.id) == hidden_reconnecting {
                        return;
                    }
                    let (Some(sp), Some(dp)) = (src.port(edge.from), src.port(edge.to)) else {
                        return;
                    };
                    if src.node(sp.node).is_none_or(|n| n.hidden)
                        || src.node(dp.node).is_none_or(|n| n.hidden)
                    {
                        return;
                    }
                    let (Some(mut a), Some(mut b)) = (
                        view_ref.port_anchor(src, edge.from).map(|p| p.point),
                        view_ref.port_anchor(src, edge.to).map(|p| p.point),
                    ) else {
                        return;
                    };
                    if pres.dragging_nodes.contains(&sp.node) {
                        a = a.offset(pres.drag_delta);
                    }
                    if pres.dragging_nodes.contains(&dp.node) {
                        b = b.offset(pres.drag_delta);
                    }
                    builder.move_to(proj.project_point(a));
                    builder.line_to(proj.project_point(b));
                    count += 1;
                });
                (count > 0).then(|| builder.build().ok()).flatten()
            } else {
                None
            };
            drop(view_ref);

            // Paint backdrop group frames underneath edges and normal nodes.
            for (rect, selected) in backdrop_groups {
                let rect_bounds = proj.project_rect(rect);
                let (fill_color, border_color) = if selected {
                    (
                        theme.node_selected_border.opacity(0.16),
                        theme.node_selected_border,
                    )
                } else {
                    (
                        theme.node_header_bg.opacity(0.45),
                        theme.node_border.opacity(0.75),
                    )
                };
                window.paint_quad(fill(rect_bounds, fill_color));
                if rect_bounds.size.width >= px(4.0) && rect_bounds.size.height >= px(4.0) {
                    window.paint_quad(outline(rect_bounds, border_color, BorderStyle::Solid));
                }
            }

            if let Some(path) = edge_path {
                window.paint_path(path, theme.edge_default.opacity(0.45));
            }

            // Paint all visible nodes with crisp fill + border contrast.
            for (rect, selected) in live_nodes {
                let rect_bounds = proj.project_rect(rect);
                let (fill_color, border_color) = if selected {
                    (
                        theme.node_selected_border.opacity(0.35),
                        theme.node_selected_border,
                    )
                } else {
                    (theme.node_bg, theme.node_border)
                };
                window.paint_quad(fill(rect_bounds, fill_color));
                if rect_bounds.size.width >= px(4.0) && rect_bounds.size.height >= px(4.0) {
                    window.paint_quad(outline(rect_bounds, border_color, BorderStyle::Solid));
                }
            }

            // Paint current viewport indicator.
            if let Some(vp_canvas) = visible_canvas {
                let vp_bounds = proj.project_rect(vp_canvas);
                window.paint_quad(fill(vp_bounds, theme.marquee_fill));
                window.paint_quad(outline(vp_bounds, theme.marquee_border, BorderStyle::Solid));
            }

            if interactive {
                let down_drag = Rc::clone(&drag_state);
                let down_canvas = canvas_weak.clone();
                let down_hitbox = hitbox.clone();
                let down_capture = map_capture;
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && down_hitbox.is_mouse_event_target(window)
                    {
                        cx.stop_propagation();
                        if let Some(cap) = &down_capture {
                            let _ = window.capture_pointer(cap, MouseButton::Left);
                        }
                        let clicked = proj.unproject_point(ev.position);
                        let grab_offset = if let Some(vp) = visible_canvas
                            && vp.contains_point(clicked)
                        {
                            let vp_center = CanvasPoint::new(
                                vp.origin.x + vp.size.width * 0.5,
                                vp.origin.y + vp.size.height * 0.5,
                            );
                            CanvasPoint::new(vp_center.x - clicked.x, vp_center.y - clicked.y)
                        } else {
                            CanvasPoint::default()
                        };
                        *down_drag.borrow_mut() = MiniMapDragState {
                            active: true,
                            locked_proj: Some(proj),
                            grab_offset,
                        };
                        if grab_offset == CanvasPoint::default()
                            && let Some(canvas_entity) = down_canvas.upgrade()
                        {
                            canvas_entity.update(cx, |c, cx| {
                                c.center_on_canvas_point(clicked, cx);
                            });
                        }
                    }
                });

                let move_drag = Rc::clone(&drag_state);
                let move_canvas = canvas_weak.clone();
                let move_capture = map_capture;
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    let state = *move_drag.borrow();
                    if phase == DispatchPhase::Capture && state.active {
                        if ev.pressed_button != Some(MouseButton::Left) {
                            *move_drag.borrow_mut() = MiniMapDragState::default();
                            if let Some(cap) = &move_capture {
                                let _ = window.release_pointer(cap);
                            }
                            return;
                        }
                        if let Some(locked) = state.locked_proj {
                            cx.stop_propagation();
                            let target = locked
                                .unproject_point(ev.position)
                                .offset(state.grab_offset);
                            if let Some(canvas_entity) = move_canvas.upgrade() {
                                canvas_entity.update(cx, |c, cx| {
                                    c.center_on_canvas_point(target, cx);
                                });
                            }
                        }
                    }
                });

                let up_drag = Rc::clone(&drag_state);
                let up_canvas = canvas_weak.clone();
                let up_capture = map_capture;
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && ev.button == MouseButton::Left
                        && up_drag.borrow().active
                    {
                        *up_drag.borrow_mut() = MiniMapDragState::default();
                        if let Some(cap) = &up_capture {
                            let _ = window.release_pointer(cap);
                        }
                        cx.stop_propagation();
                        if let Some(canvas_entity) = up_canvas.upgrade() {
                            canvas_entity.update(cx, |_, cx| cx.notify());
                        }
                    }
                });

                let cancel_drag = Rc::clone(&drag_state);
                let cancel_canvas = canvas_weak.clone();
                let cancel_capture = map_capture;
                window.on_pointer_cancel(move |_ev: &PointerCancelEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && cancel_drag.borrow().active {
                        *cancel_drag.borrow_mut() = MiniMapDragState::default();
                        if let Some(cap) = &cancel_capture {
                            let _ = window.release_pointer(cap);
                        }
                        if let Some(canvas_entity) = cancel_canvas.upgrade() {
                            canvas_entity.update(cx, |_, cx| cx.notify());
                        }
                    }
                });
            }
        },
    )
    .size_full();

    let mut panel = div()
        .w(px(w))
        .h(px(h))
        .rounded(px(8.0))
        .bg(theme.node_header_bg.opacity(0.92))
        .border_1()
        .border_color(theme.node_border)
        .overflow_hidden()
        .occlude()
        .cursor(if interactive {
            CursorStyle::Crosshair
        } else {
            CursorStyle::Arrow
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, _| ScrollWheelIntent::handled().stop_propagation())
        .child(map);

    if !interactive {
        panel = panel.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    }
    if let Some(cap) = &pointer_capture {
        panel = panel.track_pointer_capture(cap);
    }
    panel.into_any_element()
}

pub(crate) fn position_in_corner(
    child: AnyElement,
    corner: HudCorner,
    margin_px: f32,
) -> AnyElement {
    let m = px(margin_px.max(0.0));
    let mut wrap = div().absolute();
    wrap = match corner {
        HudCorner::TopLeft => wrap.left(m).top(m),
        HudCorner::TopRight => wrap.right(m).top(m),
        HudCorner::BottomLeft => wrap.left(m).bottom(m),
        HudCorner::BottomRight => wrap.right(m).bottom(m),
    };
    wrap.child(child).into_any_element()
}
