use std::cell::RefCell;
use std::ops::{Deref, DerefMut};

use egui::{Color32, Pos2, Rect, Response, Role, Sense, Ui, Vec2, WidgetInfo, vec2};
use jellyflow::{
    CanvasPaintLayer, CanvasPoint, CanvasRect, CanvasSize, CanvasView, ConnectionPreview,
    DropCommitOutcome, DropIntent, DropPreview, DropRequest, EdgeAnchor, EdgeId, EdgeKind,
    EdgeLabelItem, EdgeStyleTarget, HandlePosition, HostPartId, MeasuredPort, MiniMapNodeRect,
    MiniMapProjection, NodeEmphasis, NodeId, NodeLayoutItem, NodeLod, PortId, PortMeasurement,
    ViewPoint, ViewRect, ViewSize, ViewportTransform,
};
use rustc_hash::FxHashMap;

use crate::input::WidgetRegions;
use crate::paint::Projection;

/// Frame context passed to a [`CanvasLayerPainter`] during [`show`](crate::FlowCanvasState::show).
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct CanvasPaintContext<'a> {
    pub(crate) hull_scratch: &'a RefCell<crate::paint::HullScratch>,
    pub(crate) frame: &'a jellyflow::FramePlan,
    pub(crate) hits: &'a RefCell<jellyflow::FrameHits>,
    pub(crate) clip: Rect,
    pub(crate) host_part_min_hit_size: Vec2,
    pub layer: CanvasPaintLayer,
    /// Canvas bounds in egui screen points.
    pub rect: Rect,
    pub viewport: ViewportTransform,
    pub viewport_size: ViewSize,
    pub lod: NodeLod,
    /// World-space bounds of the full viewport, before clipping by the parent UI.
    pub visible_canvas: Option<CanvasRect>,
}

// Reusable drawing storage is independent of the published frame and layer.
impl PartialEq for CanvasPaintContext<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.frame == other.frame
            && self.hits == other.hits
            && self.clip == other.clip
            && self.host_part_min_hit_size == other.host_part_min_hit_size
            && self.layer == other.layer
            && self.rect == other.rect
            && self.viewport == other.viewport
            && self.viewport_size == other.viewport_size
            && self.lod == other.lod
            && self.visible_canvas == other.visible_canvas
    }
}

impl CanvasPaintContext<'_> {
    /// Reserve an inline editor in egui screen points before chrome measurement.
    pub fn register_editor_rect(&self, rect: Rect) {
        self.hits
            .borrow_mut()
            .push_editor_rect(self.projection().local_rect(rect));
    }

    /// Register an interactive part in egui screen points for this frame and paint layer.
    /// Reuse the same ID across frames. The last registration of an ID wins.
    pub fn register_host_part(&self, id: HostPartId, rect: Rect) {
        let projection = self.projection();
        let (_, hit) = projection.hit_region(
            projection.local_rect(rect),
            self.clip,
            self.host_part_min_hit_size,
        );
        self.hits.borrow_mut().push_host_part(id, hit, self.layer);
    }

    /// Live hulls are available on all three layers after measurement.
    pub fn container_hull(&self, node: NodeId) -> Option<&jellyflow::RoundedHull> {
        self.frame.container_hull(node)
    }

    /// Project world paths. Fill applies to convex contours. Stroke and dash lengths use screen points.
    pub fn paint_path_commands(
        &self,
        painter: &egui::Painter,
        commands: &[jellyflow::PathCommand],
        fill: Option<Color32>,
        stroke: Option<egui::Stroke>,
        dash: Option<(f32, f32)>,
    ) {
        self.hull_scratch.borrow_mut().paint(
            painter,
            self.projection(),
            commands,
            fill,
            stroke,
            dash,
        );
    }

    pub const fn layer(&self) -> CanvasPaintLayer {
        self.layer
    }

    pub const fn zoom(&self) -> f32 {
        self.viewport.zoom
    }

    fn projection(&self) -> Projection {
        Projection {
            rect: self.rect,
            viewport: self.viewport,
        }
    }

    /// Projects a world point into egui screen points.
    pub fn canvas_to_screen(&self, point: CanvasPoint) -> Option<Pos2> {
        self.projection()
            .canvas(point)
            .filter(|point| point.is_finite())
    }

    /// Converts an egui screen point to a world point using this frame's camera.
    pub fn screen_to_canvas(&self, point: Pos2) -> Option<CanvasPoint> {
        self.viewport
            .canvas_point_at_screen(self.screen_to_view(point))
    }

    /// Converts a canvas-local view point to an egui screen point.
    pub fn view_to_screen(&self, point: ViewPoint) -> Pos2 {
        self.projection().screen(point)
    }

    /// Converts an egui screen point to a canvas-local view point.
    pub fn screen_to_view(&self, point: Pos2) -> ViewPoint {
        self.projection().local(point)
    }

    /// Projects a positive world rectangle into egui screen points without clipping.
    pub fn canvas_rect_to_screen(&self, rect: CanvasRect) -> Option<Rect> {
        let screen = self.view_rect_to_screen(rect.to_view_rect(self.viewport)?);
        screen.is_finite().then_some(screen)
    }

    /// Converts a canvas-local view rectangle into egui screen points without clipping.
    pub fn view_rect_to_screen(&self, rect: ViewRect) -> Rect {
        self.projection().screen_rect(rect)
    }
}

/// Draws into the canvas clip in egui screen points using the current world projection.
pub type CanvasLayerPainter<'a, S> = dyn FnMut(&egui::Painter, &S, &CanvasPaintContext) + 'a;

/// Cards use egui screen points. Scale card dimensions by `zoom` and pass the
/// resulting socket rectangles to `track_port`.
pub struct NodeRenderContext<'a> {
    pub item: NodeLayoutItem,
    pub zoom: f32,
    pub viewport: ViewportTransform,
    pub rect: Rect,
    pub(crate) hovered_connect_side: Option<HandlePosition>,
    pub(crate) hovered_port: Option<PortId>,
    pub(crate) is_connection_target: bool,
    pub(crate) editing: bool,
    pub(crate) is_dragged: bool,
    pub(crate) is_drag_root: bool,
    pub(crate) is_viewport_moving: bool,
    pub(crate) is_camera_active: bool,
    pub(crate) is_viewport_settling: bool,
    pub(crate) formatter: &'a dyn jellyflow::CanvasA11yFormatter,
    pub(crate) is_zooming: bool,
    pub(crate) is_panning: bool,
    pub(crate) settled_zoom: f32,
    pub(crate) selected_count: usize,
    pub(crate) drop_intent: Option<DropIntent>,
    pub(crate) active_connection: Option<&'a ConnectionPreview>,
    pub(crate) suppress_text: bool,
    pub(crate) ports: PortMeasurement,
    pub(crate) widgets: WidgetRegions,
    /// Screen-space card geometry used only for this frame's interaction rings.
    pub chrome_hint: jellyflow::NodeChromeHint,
    pub(crate) accessible_label: Option<String>,
    pub(crate) port_enabled: &'a dyn Fn(PortId) -> bool,
    pub(crate) compatibility: &'a dyn Fn(PortId) -> Option<bool>,
}

impl NodeRenderContext<'_> {
    pub const fn lod(&self) -> NodeLod {
        self.item.lod
    }

    pub const fn is_zooming(&self) -> bool {
        self.is_zooming
    }

    pub const fn is_panning(&self) -> bool {
        self.is_panning
    }

    pub const fn settled_zoom(&self) -> f32 {
        self.settled_zoom
    }

    pub fn zoom_scale_ratio(&self) -> f32 {
        let ratio = self.zoom / self.settled_zoom;
        if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            1.0
        }
    }

    pub const fn is_measuring_canonical(&self) -> bool {
        self.item.accepts_canonical_measurement()
    }

    pub fn scale_px(&self, canvas_px: f32) -> f32 {
        self.item.scale_px(canvas_px, self.zoom)
    }

    pub fn scale_clamped(&self, canvas_px: f32, min_px: f32, max_px: f32) -> f32 {
        self.item
            .scale_clamped(canvas_px, self.zoom, min_px, max_px)
    }

    pub fn font_px(&self, base_pt: f32, min_px: f32, max_px: f32) -> f32 {
        self.item.font_px(base_pt, self.zoom, min_px, max_px)
    }

    pub fn quantized_zoom(&self, step: f32) -> f32 {
        self.item.quantized_zoom(self.zoom, step)
    }

    pub fn fits_screen_px(&self, min_w: f32, min_h: f32) -> bool {
        self.item.fits_screen_px(min_w, min_h)
    }

    pub const fn selected_count(&self) -> usize {
        self.selected_count
    }

    pub const fn is_drop_target(&self) -> bool {
        self.drop_intent.is_some()
    }

    pub const fn drop_intent(&self) -> Option<DropIntent> {
        self.drop_intent
    }

    pub const fn active_connection(&self) -> Option<&ConnectionPreview> {
        self.active_connection
    }

    pub const fn is_connecting(&self) -> bool {
        self.active_connection.is_some()
    }

    pub const fn id(&self) -> NodeId {
        self.item.id
    }

    pub const fn emphasis(&self) -> NodeEmphasis {
        self.item.emphasis
    }

    pub const fn hovered_connect_side(&self) -> Option<HandlePosition> {
        self.hovered_connect_side
    }

    /// Port on this node under the pointer, including when no wire is being dragged.
    #[must_use]
    pub const fn hovered_port(&self) -> Option<PortId> {
        self.hovered_port
    }

    #[must_use]
    pub fn is_port_hovered(&self, port: PortId) -> bool {
        self.hovered_port == Some(port)
    }

    pub const fn is_connection_target(&self) -> bool {
        self.is_connection_target
    }

    pub const fn is_editing(&self) -> bool {
        self.editing
    }

    /// `true` for every visually translated node during an active drag (roots plus carried
    /// subtrees and container members).
    pub const fn is_dragged(&self) -> bool {
        self.is_dragged
    }

    /// `true` strictly for explicitly dragged root nodes (excludes carried followers).
    pub const fn is_drag_root(&self) -> bool {
        self.is_drag_root
    }

    /// `true` while the camera is actively panning, animating, auto-panning, or within the
    /// post-wheel/pinch/resize settle window. Hosts can defer heavy per-card refreshes until this
    /// returns `false` or [`crate::FlowCanvasResponse::viewport_settled`] fires.
    pub const fn is_viewport_moving(&self) -> bool {
        self.is_viewport_moving
    }

    pub const fn is_camera_active(&self) -> bool {
        self.is_camera_active
    }
    pub const fn is_viewport_settling(&self) -> bool {
        self.is_viewport_settling
    }
    pub const fn can_drag(&self) -> bool {
        self.item.can_drag
    }
    pub const fn can_resize(&self) -> bool {
        self.item.can_resize
    }

    pub const fn is_muted(&self) -> bool {
        self.item.muted
    }

    pub const fn is_locked(&self) -> bool {
        self.item.locked
    }

    pub const fn has_branch_children(&self) -> bool {
        self.item.has_branch_children
    }

    pub fn port_compatibility(&self, port: PortId) -> Option<bool> {
        (self.compatibility)(port)
    }

    /// Sets a human-readable accessibility label for this node (exposed to AccessKit and screen
    /// readers). Selection, collapse, mute, and lock state descriptions are appended automatically.
    pub fn set_accessible_label(&mut self, label: impl Into<String>) {
        self.accessible_label = Some(label.into());
    }

    /// Marks `rect` (in screen points) as an interactive child control region (buttons, tags,
    /// sliders, inline editors) so primary clicks/drags inside it interact with the child widget
    /// without selecting or dragging the enclosing node card. As with `nodrag_response`,
    /// the widget owns wheel input and the canvas keeps pinch gestures.
    pub fn nodrag(&mut self, rect: Rect) {
        self.widgets.push(rect, None, None);
    }

    /// Marks the full interactive hit area (`rect | interact_rect`) and widget ID of an egui
    /// [`Response`] as a `nodrag` region so clicks anywhere within egui's hit radius
    /// (`style.interaction.interact_radius`) never leak through to card selection or dragging.
    pub fn nodrag_response(&mut self, response: &Response) {
        self.widgets
            .push(response.interact_rect, Some(response.id), None);
    }

    /// Reserve wheel input for a widget without affecting drags or pinches.
    pub fn nowheel(&mut self, rect: Rect) {
        self.interactive_region(rect, true, false, true);
    }

    /// Reserve pinch gestures (including two-finger translation) for a widget.
    pub fn nopinch(&mut self, rect: Rect) {
        self.interactive_region(rect, true, true, false);
    }

    /// Choose which gestures the canvas may handle inside a screen-space rectangle.
    /// A blocked gesture stays blocked where multiple regions overlap.
    pub fn interactive_region(
        &mut self,
        rect: Rect,
        allow_drag: bool,
        allow_wheel: bool,
        allow_pinch: bool,
    ) {
        self.widgets
            .interactive_region(rect, allow_drag, allow_wheel, allow_pinch);
    }

    /// Renders a non-selectable label inside a node card so drag-handle regions keep a normal
    /// pointer/grab cursor instead of misleadingly showing an I-beam text cursor.
    pub fn label(&self, ui: &mut Ui, text: impl Into<egui::WidgetText>) -> Response {
        ui.add(egui::Label::new(text).selectable(false))
    }

    /// Renders a text region governed by the canvas profile's `TextDragPolicy`. When the engine
    /// grants the gesture to egui, the user can select and copy characters from the label.
    pub fn selectable_text(&mut self, ui: &mut Ui, text: impl Into<egui::WidgetText>) -> Response {
        let resp = ui
            .scope(|ui| {
                ui.style_mut().interaction.multi_widget_text_select = false;
                ui.add(egui::Label::new(text).selectable(!self.suppress_text))
            })
            .inner;
        if !self.suppress_text && !ui.is_sizing_pass() {
            crate::input::track_selection(&resp);
        }
        self.widgets
            .push(resp.interact_rect, Some(resp.id), Some(self.item.id));
        resp
    }

    pub fn track_port(
        &mut self,
        ui: &Ui,
        port: PortId,
        side: HandlePosition,
        rect: Rect,
    ) -> Response {
        self.track_port_with_label(ui, port, side, rect, None)
    }

    /// Keeps the previous socket measurements when this pass cannot report a complete port set.
    /// A normal full card render with no `track_port` calls clears the previous set.
    pub fn skip_port_measurement(&mut self) {
        self.ports = PortMeasurement::Unreported;
    }

    /// Registers a port socket with an explicit accessibility label (e.g. `"Base Color input"`).
    pub fn track_port_labeled(
        &mut self,
        ui: &Ui,
        port: PortId,
        side: HandlePosition,
        rect: Rect,
        label: impl Into<String>,
    ) -> Response {
        self.track_port_with_label(ui, port, side, rect, Some(label.into()))
    }

    fn track_port_with_label(
        &mut self,
        ui: &Ui,
        port: PortId,
        side: HandlePosition,
        rect: Rect,
        label: Option<String>,
    ) -> Response {
        let offset = (rect.min - self.rect.min) / self.zoom;
        let size = rect.size() / self.zoom;
        let bounds = CanvasRect::new(
            CanvasPoint::new(offset.x, offset.y),
            CanvasSize::new(size.x, size.y),
        );
        if bounds.is_positive_finite() {
            let measured = MeasuredPort {
                id: port,
                side,
                rect_in_node: bounds,
            };
            match &mut self.ports {
                PortMeasurement::Empty => self.ports = PortMeasurement::Measured(vec![measured]),
                PortMeasurement::Measured(ports) => ports.push(measured),
                _ => {}
            }
        }
        let resp = ui.interact(rect, ui.scope_id().with(port), Sense::hover());
        resp.widget_info(|| {
            let enabled = (self.port_enabled)(port);
            WidgetInfo::labeled(
                Role::Group,
                enabled,
                self.formatter.format(jellyflow::CanvasA11yElement::Port {
                    port,
                    label: label.as_deref(),
                    side: Some(side),
                    enabled,
                }),
            )
        });
        resp
    }
}

pub type EdgeHalo = jellyflow::EdgeHalo<Color32>;
pub type EdgeStyle = jellyflow::EdgeStyle<Color32>;
pub type MiniMapNodeStyle = jellyflow::MiniMapNodeStyle<Color32>;

/// Geometry shared by the native minimap and a host-painted overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapPaintContext {
    pub projection: MiniMapProjection,
    /// Minimap panel in egui screen points, before clipping to the parent UI.
    pub panel_rect: Rect,
    /// The projection is held fixed during a minimap drag.
    pub frozen: bool,
    canvas_origin: Pos2,
}

impl MiniMapPaintContext {
    /// Creates a context using the egui screen position of the canvas's top-left corner.
    pub fn new(projection: MiniMapProjection, canvas_origin: Pos2, frozen: bool) -> Self {
        let rect = projection.panel_rect;
        Self {
            projection,
            panel_rect: Rect::from_min_size(
                canvas_origin + vec2(rect.origin.x, rect.origin.y),
                vec2(rect.size.width, rect.size.height),
            ),
            frozen,
            canvas_origin,
        }
    }

    /// Projects a world point onto the minimap in egui screen points.
    pub fn canvas_to_screen(&self, point: CanvasPoint) -> Option<Pos2> {
        let point = self.view_to_screen(self.projection.canvas_to_minimap(point));
        point.is_finite().then_some(point)
    }

    /// Projects a positive world rectangle onto the minimap, preserving its scaled extent.
    pub fn canvas_rect_to_screen(&self, rect: CanvasRect) -> Option<Rect> {
        let screen =
            self.view_rect_to_screen(self.projection.canvas_rect_to_minimap_unclamped(rect)?);
        screen.is_finite().then_some(screen)
    }

    /// Converts a minimap projection point from canvas-local view space to egui screen points.
    pub fn view_to_screen(&self, point: ViewPoint) -> Pos2 {
        self.canvas_origin + vec2(point.x, point.y)
    }

    /// Converts a minimap projection rectangle from canvas-local view space to egui screen points.
    pub fn view_rect_to_screen(&self, rect: ViewRect) -> Rect {
        Rect::from_min_size(
            self.view_to_screen(rect.origin),
            vec2(rect.size.width, rect.size.height),
        )
    }
}

pub type MiniMapNodeTarget = MiniMapNodeRect;
pub type NodeRenderer<'a, S> = dyn FnMut(&mut Ui, &S, &mut NodeRenderContext<'_>) + 'a;
/// Receives each visible target once per frame. Use target.role() for interaction
/// state and return resting widths unless automatic emphasis is disabled.
/// Exiting items carry retained facts and may no longer exist in the source.
pub type EdgeStyleResolver<'a, S> = dyn FnMut(&S, EdgeStyleTarget<'_>) -> EdgeStyle + 'a;
pub type ContainerHullStyleResolver<'a, S> =
    dyn FnMut(&S, NodeId) -> jellyflow::ContainerHullOverride<Color32> + 'a;
pub type MiniMapStyleResolver<'a, S> = dyn FnMut(&S, MiniMapNodeTarget) -> MiniMapNodeStyle + 'a;
/// Draws between the minimap scene and its viewport lens, using the minimap's clip rectangle.
pub type MiniMapOverlayPainter<'a, S> = dyn FnMut(&egui::Painter, &S, &MiniMapPaintContext) + 'a;
pub type EdgeSpliceResolver<'a, S> =
    dyn FnMut(&S, EdgeId, NodeId) -> Option<(EdgeAnchor, EdgeAnchor)> + 'a;
pub type DropHandler<'a, S> =
    dyn FnMut(&mut S, &jellyflow::CanvasView, DropRequest) -> DropCommitOutcome + 'a;
pub type DragPreviewHandler<'a, S> = dyn FnMut(&S, &CanvasView, &DropPreview, &[NodeId]) -> Option<FxHashMap<NodeId, CanvasPoint>>
    + 'a;
type OverlayRenderer<'a, S, T> = dyn FnMut(&mut Ui, &S, T) + 'a;

/// Resolves an overlay's extent in egui screen points without mounting widgets.
pub type ScreenOverlaySizeResolver<'a, S, T> = dyn FnMut(&egui::Painter, &S, &T) -> Vec2 + 'a;

/// Resolves the extent of an edge label from its text and projected anchor.
pub type LabelSizeResolver<'a, S> = ScreenOverlaySizeResolver<'a, S, EdgeLabelContext>;

/// An overlay's extent in unzoomed screen points and its renderer. The canvas
/// positions and clips this box before invoking the renderer.
pub struct ScreenOverlay<'a, S: ?Sized, T> {
    size: Vec2,
    size_resolver: Option<&'a mut ScreenOverlaySizeResolver<'a, S, T>>,
    pub(crate) render: &'a mut OverlayRenderer<'a, S, T>,
}

impl<'a, S: ?Sized, T> ScreenOverlay<'a, S, T> {
    pub fn new(size: Vec2, render: &'a mut OverlayRenderer<'a, S, T>) -> Self {
        Self {
            size,
            size_resolver: None,
            render,
        }
    }

    /// Measure each overlay at the final zoom before mounting its UI. For label and chrome
    /// contexts, `rect` starts as a zero-size rectangle at the projected anchor.
    pub fn with_size_resolver(
        size_resolver: &'a mut ScreenOverlaySizeResolver<'a, S, T>,
        render: &'a mut OverlayRenderer<'a, S, T>,
    ) -> Self {
        Self {
            size: Vec2::ZERO,
            size_resolver: Some(size_resolver),
            render,
        }
    }

    pub(crate) fn measure(&mut self, painter: &egui::Painter, source: &S, context: &T) -> Vec2 {
        self.size_resolver
            .as_mut()
            .map_or(self.size, |resolve| resolve(painter, source, context))
    }
}

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct EdgeLabelContext {
    /// True only for the slot targeted by an active edge attachment.
    pub attach_target: bool,
    /// Text of this slot, including independently anchored extra labels.
    pub text: String,
    pub item: EdgeLabelItem,
    pub rect: Rect,
    pub zoom: f32,
}

impl EdgeLabelContext {
    pub const fn tangent(&self) -> CanvasPoint {
        self.item.tangent
    }
    pub const fn kind(&self) -> EdgeKind {
        self.item.kind
    }
}

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SelectionOverlayContext {
    /// Pane-local placement, populated after measurement for floating renderers.
    pub placement: Option<jellyflow::OverlayPlacementOutcome>,
    pub selected_nodes: Vec<NodeId>,
    pub bounds: Rect,
    pub rect: Rect,
    pub zoom: f32,
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct NodeHoverChromeContext {
    /// Pane-local placement, populated after measurement for floating renderers.
    pub placement: Option<jellyflow::OverlayPlacementOutcome>,
    pub item: NodeLayoutItem,
    pub rect: Rect,
    pub zoom: f32,
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct EdgeHoverActionContext {
    /// Pane-local placement, populated after measurement for floating renderers.
    pub placement: Option<jellyflow::OverlayPlacementOutcome>,
    pub edge: EdgeId,
    pub screen_pos: Pos2,
    pub rect: Rect,
    pub zoom: f32,
}

/// Post-measurement geometry for one visible card, in egui screen points.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct NodeAdornmentContext {
    pub item: NodeLayoutItem,
    pub zoom: f32,
    pub viewport: ViewportTransform,
    pub node_rect: Rect,
    /// Pane-local logical pixels, shared with GPUI and the placement solver.
    pub hull_top_left: Option<ViewPoint>,
    /// Native egui screen points, including the pane offset.
    pub hull_top_right: Option<Pos2>,
    /// Interactive slot under the pointer on this node, if any.
    pub hovered_slot: Option<u32>,
}

impl NodeAdornmentContext {
    /// The left hull anchor in the same egui coordinates as `hull_top_right`.
    #[must_use]
    pub fn hull_top_left_pos(&self) -> Option<Pos2> {
        let local = self.hull_top_left?;
        let origin = self.item.screen_rect().origin;
        Some(self.node_rect.min + vec2(local.x - origin.x, local.y - origin.y))
    }

    #[must_use]
    pub const fn is_slot_hovered(&self, slot: u32) -> bool {
        matches!(self.hovered_slot, Some(hovered) if hovered == slot)
    }
}

/// Collects shapes outside native card layout. Slots are local to the node.
pub struct NodeAdornments<'a> {
    pub(crate) role: jellyflow::AdornmentRole,
    pub(crate) item: NodeLayoutItem,
    pub(crate) projection: Projection,
    pub(crate) backdrop: &'a mut Vec<egui::Shape>,
    pub(crate) clip: Rect,
    pub(crate) min_hit_size: Vec2,
    pub(crate) foreground: &'a mut Vec<egui::Shape>,
    pub(crate) hits: &'a mut jellyflow::FrameHits,
}

impl NodeAdornments<'_> {
    /// Apply this role to the next passive or interactive adornment only.
    pub fn with_role(&mut self, role: jellyflow::AdornmentRole) -> &mut Self {
        self.role = role;
        self
    }
    fn bounds(
        &self,
        placement: jellyflow::AdornmentPlacement,
        size: Vec2,
    ) -> Option<jellyflow::ViewRect> {
        let size = ViewSize::new(size.x, size.y);
        let rect = jellyflow::ViewRect::new(
            placement.resolve_top_left(self.item.screen_rect(), size),
            size,
        );
        rect.is_positive_finite().then_some(rect)
    }

    /// Place a decorative shape behind edges or above foreground cards.
    pub fn passive(
        &mut self,
        layer: jellyflow::NodeLayer,
        placement: jellyflow::AdornmentPlacement,
        size: Vec2,
        draw: impl FnOnce(Rect) -> egui::Shape,
    ) {
        let role = std::mem::take(&mut self.role);
        let Some(bounds) = self.bounds(placement, size) else {
            return;
        };
        let shapes = match layer {
            jellyflow::NodeLayer::Backdrop => &mut self.backdrop,
            jellyflow::NodeLayer::Foreground => &mut self.foreground,
            jellyflow::NodeLayer::MeasureOnly => return,
        };
        let (visual, _) = self.projection.hit_region(bounds, self.clip, Vec2::ZERO);
        self.hits.push_passive_adornment(visual, role);
        shapes.push(draw(self.projection.screen_rect(bounds)));
    }

    /// Paint above the cards and publish this slot for NodeAdornmentClicked.
    pub fn interactive(
        &mut self,
        slot: u32,
        placement: jellyflow::AdornmentPlacement,
        size: Vec2,
        draw: impl FnOnce(Rect) -> egui::Shape,
    ) {
        let role = std::mem::take(&mut self.role);
        let Some(bounds) = self.bounds(placement, size) else {
            return;
        };
        let rect = self.projection.screen_rect(bounds);
        self.foreground.push(draw(rect));
        let (visual, hit) = self
            .projection
            .hit_region(bounds, self.clip, self.min_hit_size);
        self.hits
            .push_adornment_rects(self.item.id, slot, visual, hit, role);
    }
}

pub type NodeAdornment<'a, S> = dyn FnMut(&S, &NodeAdornmentContext, &mut NodeAdornments<'_>) + 'a;

/// Geometry for custom drop feedback in egui screen points.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct DropPreviewContext {
    pub preview: DropPreview,
    pub viewport: ViewportTransform,
    pub rect: Rect,
    /// Exact painted attach slot, excluding any hit expansion.
    pub label_rect: Option<Rect>,
}

/// Return true to replace all default drop overlay ink, including the label highlight.
pub type DropPreviewPainter<'a, S> = dyn FnMut(&egui::Painter, &S, DropPreviewContext) -> bool + 'a;

/// Borrowed callbacks for one `show` call. Drop handlers run synchronously before
/// layout. Renderers see the resulting shared graph snapshot.
#[non_exhaustive]
pub struct FlowCanvasCallbacks<'a, S: ?Sized> {
    pub node: &'a mut NodeRenderer<'a, S>,
    pub node_adornments: Option<&'a mut NodeAdornment<'a, S>>,
    pub paint_layer: Option<&'a mut CanvasLayerPainter<'a, S>>,
    pub edge_style: Option<&'a mut EdgeStyleResolver<'a, S>>,
    /// Override the global hull style per container. Return Hide to suppress the hull.
    pub hull_style: Option<&'a mut ContainerHullStyleResolver<'a, S>>,
    pub minimap_style: Option<&'a mut MiniMapStyleResolver<'a, S>>,
    pub drop_preview_painter: Option<&'a mut DropPreviewPainter<'a, S>>,
    pub edge_splice: Option<&'a mut EdgeSpliceResolver<'a, S>>,
    /// Owns the entire commit, taking precedence over edge_splice.
    pub on_drop_handler: Option<&'a mut DropHandler<'a, S>>,
    /// Returns speculative positions when the engine enters a new drop slot.
    pub on_drag_preview: Option<&'a mut DragPreviewHandler<'a, S>>,
    pub edge_label: Option<ScreenOverlay<'a, S, EdgeLabelContext>>,
    pub selection_overlay: Option<ScreenOverlay<'a, S, SelectionOverlayContext>>,
    pub node_hover_chrome: Option<ScreenOverlay<'a, S, NodeHoverChromeContext>>,
    pub edge_hover_action: Option<ScreenOverlay<'a, S, EdgeHoverActionContext>>,
}

impl<'a, S: ?Sized> FlowCanvasCallbacks<'a, S> {
    pub fn new(node: &'a mut NodeRenderer<'a, S>) -> Self {
        Self {
            node,
            node_adornments: None,
            paint_layer: None,
            edge_style: None,
            hull_style: None,
            minimap_style: None,
            drop_preview_painter: None,
            edge_splice: None,
            on_drop_handler: None,
            on_drag_preview: None,
            edge_label: None,
            selection_overlay: None,
            node_hover_chrome: None,
            edge_hover_action: None,
        }
    }

    /// Paint world-space content through the panel-clipped painter below the lens.
    pub fn on_paint_minimap_overlay(
        self,
        painter: impl FnMut(&egui::Painter, &S, &MiniMapPaintContext) + 'a,
    ) -> FlowCanvasCallbacksWithMinimap<'a, S> {
        self.with_minimap_overlay_painter(painter)
    }

    /// Paints custom world content after the minimap scene and before its viewport lens.
    pub fn with_minimap_overlay_painter(
        self,
        painter: impl FnMut(&egui::Painter, &S, &MiniMapPaintContext) + 'a,
    ) -> FlowCanvasCallbacksWithMinimap<'a, S> {
        FlowCanvasCallbacksWithMinimap {
            callbacks: self,
            overlay: Box::new(painter),
        }
    }

    /// Installs the resolver for all edge roles, including previews and retained exits.
    pub fn with_edge_style_resolver(mut self, resolver: &'a mut EdgeStyleResolver<'a, S>) -> Self {
        self.edge_style = Some(resolver);
        self
    }

    pub(crate) fn resolve_edge_style(
        &mut self,
        source: &S,
        target: EdgeStyleTarget<'_>,
    ) -> EdgeStyle {
        self.edge_style
            .as_mut()
            .map_or_else(EdgeStyle::default, |resolve| resolve(source, target))
    }

    pub fn on_paint_layer(&mut self, painter: &'a mut CanvasLayerPainter<'a, S>) -> &mut Self {
        self.paint_layer = Some(painter);
        self
    }

    pub fn on_drop_handler(&mut self, handler: &'a mut DropHandler<'a, S>) -> &mut Self {
        self.on_drop_handler = Some(handler);
        self
    }

    pub fn on_drag_preview(&mut self, preview: &'a mut DragPreviewHandler<'a, S>) -> &mut Self {
        self.on_drag_preview = Some(preview);
        self
    }
}

/// Canvas callbacks with an owned minimap overlay painter.
pub struct FlowCanvasCallbacksWithMinimap<'a, S: ?Sized> {
    callbacks: FlowCanvasCallbacks<'a, S>,
    overlay: Box<MiniMapOverlayPainter<'a, S>>,
}

impl<'a, S: ?Sized> FlowCanvasCallbacksWithMinimap<'a, S> {
    /// Installs the resolver for all edge roles, including previews and retained exits.
    pub fn with_edge_style_resolver(mut self, resolver: &'a mut EdgeStyleResolver<'a, S>) -> Self {
        self.callbacks = self.callbacks.with_edge_style_resolver(resolver);
        self
    }

    /// Replaces the minimap overlay painter.
    pub fn with_minimap_overlay_painter(
        mut self,
        painter: impl FnMut(&egui::Painter, &S, &MiniMapPaintContext) + 'a,
    ) -> Self {
        self.overlay = Box::new(painter);
        self
    }

    /// Replaces the minimap overlay painter.
    pub fn on_paint_minimap_overlay(
        self,
        painter: impl FnMut(&egui::Painter, &S, &MiniMapPaintContext) + 'a,
    ) -> Self {
        self.with_minimap_overlay_painter(painter)
    }

    pub fn on_paint_layer(&mut self, painter: &'a mut CanvasLayerPainter<'a, S>) -> &mut Self {
        self.callbacks.on_paint_layer(painter);
        self
    }

    pub fn on_drop_handler(&mut self, handler: &'a mut DropHandler<'a, S>) -> &mut Self {
        self.callbacks.on_drop_handler(handler);
        self
    }

    pub fn on_drag_preview(&mut self, preview: &'a mut DragPreviewHandler<'a, S>) -> &mut Self {
        self.callbacks.on_drag_preview(preview);
        self
    }
}

impl<'a, S: ?Sized> Deref for FlowCanvasCallbacksWithMinimap<'a, S> {
    type Target = FlowCanvasCallbacks<'a, S>;

    fn deref(&self) -> &Self::Target {
        &self.callbacks
    }
}

impl<S: ?Sized> DerefMut for FlowCanvasCallbacksWithMinimap<'_, S> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.callbacks
    }
}

/// Callbacks usable with [`FlowCanvasState::show`](crate::FlowCanvasState::show).
pub trait CanvasCallbacks<'a, S: ?Sized> {
    /// Borrows the canvas callbacks and optional overlay for one frame.
    fn parts(
        &mut self,
    ) -> (
        &mut FlowCanvasCallbacks<'a, S>,
        Option<&mut MiniMapOverlayPainter<'a, S>>,
    );
}

impl<'a, S: ?Sized> CanvasCallbacks<'a, S> for FlowCanvasCallbacks<'a, S> {
    fn parts(
        &mut self,
    ) -> (
        &mut FlowCanvasCallbacks<'a, S>,
        Option<&mut MiniMapOverlayPainter<'a, S>>,
    ) {
        (self, None)
    }
}

impl<'a, S: ?Sized> CanvasCallbacks<'a, S> for FlowCanvasCallbacksWithMinimap<'a, S> {
    fn parts(
        &mut self,
    ) -> (
        &mut FlowCanvasCallbacks<'a, S>,
        Option<&mut MiniMapOverlayPainter<'a, S>>,
    ) {
        (&mut self.callbacks, Some(self.overlay.as_mut()))
    }
}
