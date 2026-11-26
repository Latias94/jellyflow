use std::cell::{Cell, RefCell};
use std::rc::Rc;

use jellyflow::{CanvasPoint, CanvasRect, CanvasSize, CanvasView, ViewPoint, ViewRect};
use open_gpui::{
    AnyElement, BorderStyle, Bounds, Context, CursorStyle, DispatchPhase, HitboxBehavior,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, Render, ScrollWheelIntent, Styled, WeakEntity, Window, canvas,
    div, fill, outline, point, px, size,
};

use crate::canvas::{CanvasDataSource, GraphCanvas};
use crate::layout_cache::SceneGeometryBridge;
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
}

impl Default for MiniMapConfig {
    fn default() -> Self {
        Self {
            corner: HudCorner::BottomRight,
            size: CanvasSize::new(184.0, 122.0),
            margin_px: 12.0,
            padding_px: 10.0,
            interactive: true,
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
}

/// Standalone Open GPUI MiniMap view that mirrors and pans an existing `GraphCanvas<S>`.
pub struct MiniMap<S: CanvasDataSource + 'static> {
    canvas: WeakEntity<GraphCanvas<S>>,
    config: MiniMapConfig,
    dragging: Rc<Cell<bool>>,
}

impl<S: CanvasDataSource + 'static> MiniMap<S> {
    #[must_use]
    pub fn new(canvas: WeakEntity<GraphCanvas<S>>, config: MiniMapConfig) -> Self {
        Self {
            canvas,
            config,
            dragging: Rc::new(Cell::new(false)),
        }
    }
}

impl<S: CanvasDataSource + 'static> Render for MiniMap<S> {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(canvas_entity) = self.canvas.upgrade() else {
            return div().into_any_element();
        };
        let canvas_ref = canvas_entity.read(cx);
        render_minimap_panel(
            canvas_ref.source().clone(),
            canvas_ref.shared_view(),
            canvas_ref.geometry_bridge(),
            self.canvas.clone(),
            canvas_ref.theme(),
            self.config,
            Rc::clone(&self.dragging),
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

pub(crate) fn render_minimap_overlay<S: CanvasDataSource + 'static>(
    source: open_gpui::Entity<S>,
    view: Rc<RefCell<CanvasView>>,
    geometry: SceneGeometryBridge,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
    theme: GraphTheme,
    config: MiniMapConfig,
    dragging: Rc<Cell<bool>>,
) -> AnyElement {
    let panel = render_minimap_panel(source, view, geometry, canvas_weak, theme, config, dragging);
    position_in_corner(panel, config.corner, config.margin_px)
}

fn render_minimap_panel<S: CanvasDataSource + 'static>(
    source: open_gpui::Entity<S>,
    view: Rc<RefCell<CanvasView>>,
    geometry: SceneGeometryBridge,
    canvas_weak: WeakEntity<GraphCanvas<S>>,
    theme: GraphTheme,
    config: MiniMapConfig,
    dragging: Rc<Cell<bool>>,
) -> AnyElement {
    let w = config.size.width.max(80.0);
    let h = config.size.height.max(60.0);
    let pad = config.padding_px.max(4.0);
    let interactive = config.interactive;

    let map = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            let src = source.read(cx);
            let view_ref = view.borrow();
            let vp_size = geometry.viewport_size();
            let visible_canvas = if vp_size.is_positive_finite() {
                ViewRect::new(ViewPoint::default(), vp_size).to_canvas_rect(view_ref.viewport)
            } else {
                None
            };
            let content = view_ref.content_bounds(src, false);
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
            let Some(proj) = MiniMapProjection::build(world, bounds, pad) else {
                return;
            };

            // Paint all visible nodes
            let mut node_quads = Vec::new();
            for &nid in &view_ref.draw_order {
                let Some(facts) = src.node(nid) else {
                    continue;
                };
                if facts.hidden {
                    continue;
                }
                let Some(rect) = view_ref.node_rect(src, nid) else {
                    continue;
                };
                let selected = view_ref.selection.nodes.contains(&nid);
                let color = if selected {
                    theme.node_selected_border
                } else {
                    theme.node_border
                };
                node_quads.push((proj.project_rect(rect), color));
            }
            drop(view_ref);

            for (rect_bounds, color) in node_quads {
                window.paint_quad(fill(rect_bounds, color));
            }

            // Paint current viewport indicator
            if let Some(vp_canvas) = visible_canvas {
                let vp_bounds = proj.project_rect(vp_canvas);
                window.paint_quad(fill(vp_bounds, theme.marquee_fill));
                window.paint_quad(outline(vp_bounds, theme.marquee_border, BorderStyle::Solid));
            }

            if interactive {
                let down_drag = Rc::clone(&dragging);
                let down_canvas = canvas_weak.clone();
                let down_hitbox = hitbox.clone();
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && down_hitbox.is_mouse_event_target(window)
                    {
                        cx.stop_propagation();
                        down_drag.set(true);
                        let target = proj.unproject_point(ev.position);
                        if let Some(canvas_entity) = down_canvas.upgrade() {
                            canvas_entity.update(cx, |c, cx| {
                                c.center_on_canvas_point(target, cx);
                            });
                        }
                    }
                });

                let move_drag = Rc::clone(&dragging);
                let move_canvas = canvas_weak.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                    if phase == DispatchPhase::Capture && move_drag.get() {
                        cx.stop_propagation();
                        let target = proj.unproject_point(ev.position);
                        if let Some(canvas_entity) = move_canvas.upgrade() {
                            canvas_entity.update(cx, |c, cx| {
                                c.center_on_canvas_point(target, cx);
                            });
                        }
                    }
                });

                let up_drag = Rc::clone(&dragging);
                window.on_mouse_event(move |_ev: &MouseUpEvent, phase, _window, cx| {
                    if phase == DispatchPhase::Capture && up_drag.get() {
                        up_drag.set(false);
                        cx.stop_propagation();
                    }
                });
            }
        },
    )
    .size_full();

    div()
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
        .child(map)
        .into_any_element()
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
