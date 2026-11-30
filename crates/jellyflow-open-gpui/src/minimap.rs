use std::cell::RefCell;
use std::rc::Rc;

use jellyflow::{
    CanvasPoint, CanvasSize, CanvasView, GraphStore, MiniMapProjection, MiniMapScene, ViewPoint,
    ViewRect, ViewSize, build_minimap_scene,
};
use open_gpui::{
    AnyElement, BorderStyle, Bounds, Context, CursorStyle, HitboxBehavior, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, PathBuilder, Pixels, Point,
    PointerCaptureHandle, Render, ScrollWheelIntent, Styled, Subscription, WeakEntity, Window,
    canvas, div, fill, outline, point, px, size,
};

use crate::canvas::{CanvasDataSource, GraphCanvas};
use crate::layout_cache::SceneGeometryBridge;
use crate::scene::FrameSceneState;
use crate::theme::GraphTheme;

mod drag;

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
    // Freeze the projection for both painting and navigation until the drag ends.
    locked_projection: Option<MiniMapProjection>,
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
    let map = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            let src = source.read(cx);
            let view = view.borrow();
            let frame = frame_scene.borrow();
            let viewport_size = geometry.viewport_size();
            let Some(projection) = drag_state.borrow().locked_projection.or_else(|| {
                let world = MiniMapProjection::world_bounds(
                    src,
                    &view,
                    &frame.presentation,
                    viewport_size,
                )?;
                let panel = ViewRect::new(
                    view_point(bounds.origin),
                    ViewSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32()),
                );
                MiniMapProjection::build(world, panel, config.padding_px.max(4.0))
            }) else {
                return;
            };
            let scene = build_minimap_scene(
                src,
                &view,
                &frame.presentation,
                viewport_size,
                projection,
                config.show_edges,
            );
            let viewport = view.viewport;
            drop(view);
            drop(frame);

            paint_minimap_scene(window, scene, theme);
            if config.interactive {
                // Hit-test the actual viewport at any scale. The indicator has a minimum size.
                let visible_canvas =
                    ViewRect::new(ViewPoint::default(), viewport_size).to_canvas_rect(viewport);
                drag::register(
                    window,
                    hitbox,
                    drag_state,
                    canvas_weak,
                    pointer_capture,
                    projection,
                    visible_canvas,
                );
            }
        },
    )
    .size_full();

    let mut panel = div()
        .w(px(config.size.width.max(80.0)))
        .h(px(config.size.height.max(60.0)))
        .rounded(px(8.0))
        .bg(theme.node_header_bg.opacity(0.92))
        .border_1()
        .border_color(theme.node_border)
        .overflow_hidden()
        .occlude()
        .cursor(if config.interactive {
            CursorStyle::Crosshair
        } else {
            CursorStyle::Arrow
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, _| ScrollWheelIntent::handled().stop_propagation())
        .child(map);

    if !config.interactive {
        panel = panel.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    }
    if let Some(cap) = &pointer_capture {
        panel = panel.track_pointer_capture(cap);
    }
    panel.into_any_element()
}

fn paint_minimap_scene(window: &mut Window, scene: MiniMapScene, theme: GraphTheme) {
    let selected_border = theme.node_selected_border;
    let group_fill = theme.node_header_bg.opacity(0.45);
    let group_border = theme.node_border.opacity(0.75);
    for group in scene.groups {
        let (fill_color, border_color) = if group.selected {
            (selected_border.opacity(0.16), selected_border)
        } else {
            (group_fill, group_border)
        };
        paint_node_rect(window, group.rect, fill_color, border_color);
    }

    if !scene.edges.is_empty() {
        let mut builder = PathBuilder::stroke(px(1.0));
        for (start, end) in scene.edges {
            builder.move_to(pixel_point(start));
            builder.line_to(pixel_point(end));
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, theme.edge_default.opacity(0.45));
        }
    }

    for node in scene.nodes {
        let (fill_color, border_color) = if node.selected {
            (selected_border.opacity(0.35), selected_border)
        } else {
            (theme.node_bg, theme.node_border)
        };
        paint_node_rect(window, node.rect, fill_color, border_color);
    }
    if scene.viewport_rect.is_positive_finite() {
        let bounds = pixel_bounds(scene.viewport_rect);
        window.paint_quad(fill(bounds, theme.marquee_fill));
        window.paint_quad(outline(bounds, theme.marquee_border, BorderStyle::Solid));
    }
}

fn paint_node_rect(window: &mut Window, rect: ViewRect, fill_color: Hsla, border_color: Hsla) {
    let bounds = pixel_bounds(rect);
    window.paint_quad(fill(bounds, fill_color));
    if bounds.size.width >= px(4.0) && bounds.size.height >= px(4.0) {
        window.paint_quad(outline(bounds, border_color, BorderStyle::Solid));
    }
}

fn view_point(position: Point<Pixels>) -> ViewPoint {
    ViewPoint::new(position.x.as_f32(), position.y.as_f32())
}

fn pixel_point(position: ViewPoint) -> Point<Pixels> {
    point(px(position.x), px(position.y))
}

fn pixel_bounds(rect: ViewRect) -> Bounds<Pixels> {
    Bounds::new(
        pixel_point(rect.origin),
        size(px(rect.size.width), px(rect.size.height)),
    )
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
