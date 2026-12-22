//! Node/edge-label/edge-style rendering contracts, per-frame port measurement recording,
//! active-connection port compatibility queries, viewport-aware entity LRU cache, and cross-pane
//! drag payload.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::backend::{
    AnyElement, App, Bounds, Entity, HitboxBehavior, HitboxId, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Point, Styled as _, Window, canvas, div,
};
use jellyflow::{
    CanvasPoint, CanvasRect, ConnectionPreview, DropIntent, DropPreview, DropSideBadge, EdgeId,
    EdgeKind, EdgeLabelItem, EdgeMarkerKind, FrameHits, HandlePosition, HostPartId,
    MiniMapProjection, NodeEmphasis, NodeId, NodeLayoutItem, NodeLod, PortId, ViewEdgeId,
    ViewPoint, ViewRect, ViewSize, ViewportTransform,
};
use rustc_hash::{FxHashMap, FxHashSet};

pub use jellyflow::{CanvasPaintLayer, ExternalDragPayload, StrokeCap};

/// Frame context passed to a [`CanvasLayerPainter`] during painting.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CanvasPaintContext {
    pub(crate) frame: Rc<jellyflow::FramePlan>,
    pub(crate) hits: Rc<RefCell<FrameHits>>,
    pub(crate) min_hit_size: ViewSize,
    pub(crate) hit_clip: ViewRect,
    pub layer: CanvasPaintLayer,
    /// Canvas bounds in window-local logical pixels.
    pub bounds: Bounds<Pixels>,
    pub viewport: ViewportTransform,
    pub viewport_size: ViewSize,
    pub lod: NodeLod,
    /// World-space bounds of the viewport, for culling custom content.
    pub visible_canvas: Option<CanvasRect>,
}

impl CanvasPaintContext {
    /// Registers a window-local region on this paint layer for the current frame.
    /// Register it again on each paint. The last registration for an ID wins.
    pub fn register_host_part(&self, id: HostPartId, rect: Bounds<Pixels>) {
        let visual = local_rect(self.bounds.origin, rect);
        let (_, hit) = jellyflow::clip_hit_rect(visual, self.hit_clip, self.min_hit_size);
        self.hits.borrow_mut().push_host_part(id, hit, self.layer);
    }

    /// Live hull including this frame's drag, resize and layout previews.
    #[must_use]
    pub fn container_hull(&self, node: NodeId) -> Option<&jellyflow::RoundedHull> {
        self.frame.container_hull(node)
    }

    #[must_use]
    pub const fn layer(&self) -> CanvasPaintLayer {
        self.layer
    }

    #[must_use]
    pub const fn zoom(&self) -> f32 {
        self.viewport.zoom
    }

    /// Projects a world point into window-local logical pixels.
    #[must_use]
    pub fn canvas_to_window(&self, point: CanvasPoint) -> Option<Point<Pixels>> {
        super::paint::canvas_to_window(self.bounds.origin, self.viewport, point)
    }

    /// Converts a window-local point into world space using this frame's viewport.
    #[must_use]
    pub fn window_to_canvas(&self, point: Point<Pixels>) -> Option<CanvasPoint> {
        self.window_to_view(point).to_canvas_point(self.viewport)
    }

    /// Converts a canvas-local logical pixel point into window coordinates.
    #[must_use]
    pub fn view_to_window(&self, point: ViewPoint) -> Point<Pixels> {
        super::paint::view_to_window(self.bounds.origin, point)
    }

    /// Converts a window-local point into logical pixels relative to the canvas origin.
    #[must_use]
    pub fn window_to_view(&self, point: Point<Pixels>) -> ViewPoint {
        super::paint::window_to_view(self.bounds.origin, point)
    }

    /// Projects a positive world rectangle without clipping it to the viewport.
    #[must_use]
    pub fn canvas_rect_to_window(&self, rect: CanvasRect) -> Option<Bounds<Pixels>> {
        Some(self.view_rect_to_window(rect.to_view_rect(self.viewport)?))
    }

    /// Converts a canvas-local logical pixel rectangle into window coordinates.
    #[must_use]
    pub fn view_rect_to_window(&self, rect: ViewRect) -> Bounds<Pixels> {
        super::paint::view_rect_to_window(self.bounds.origin, rect)
    }
}

/// Projection and geometry for custom drawing inside the minimap panel.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapPaintContext {
    pub projection: MiniMapProjection,
    /// Panel bounds in window-local logical pixels before clipping.
    pub panel_rect: Bounds<Pixels>,
    /// Whether a minimap drag is holding the projection fixed.
    pub frozen: bool,
    window_origin: Point<Pixels>,
}

impl MiniMapPaintContext {
    /// Creates a context using the window-local origin of the canvas element.
    #[must_use]
    pub fn new(projection: MiniMapProjection, window_origin: Point<Pixels>, frozen: bool) -> Self {
        Self {
            projection,
            panel_rect: super::paint::view_rect_to_window(window_origin, projection.panel_rect),
            frozen,
            window_origin,
        }
    }

    /// Projects a world point into window-local logical pixels through the minimap.
    #[must_use]
    pub fn canvas_to_window(&self, point: CanvasPoint) -> Option<Point<Pixels>> {
        let point = self.view_to_window(self.projection.canvas_to_minimap(point));
        (point.x.as_f32().is_finite() && point.y.as_f32().is_finite()).then_some(point)
    }

    /// Projects a positive world rectangle at the minimap scale.
    #[must_use]
    pub fn canvas_rect_to_window(&self, rect: CanvasRect) -> Option<Bounds<Pixels>> {
        if !rect.is_positive_finite() {
            return None;
        }
        let view = ViewRect::new(
            self.projection.canvas_to_minimap(rect.origin),
            rect.size.to_view_size(self.projection.scale)?,
        );
        let bounds = self.view_rect_to_window(view);
        (view.is_positive_finite()
            && bounds.left().as_f32().is_finite()
            && bounds.top().as_f32().is_finite()
            && bounds.right().as_f32().is_finite()
            && bounds.bottom().as_f32().is_finite())
        .then_some(bounds)
    }

    /// Converts a point in logical pixels relative to the canvas into window coordinates.
    #[must_use]
    pub fn view_to_window(&self, point: ViewPoint) -> Point<Pixels> {
        super::paint::view_to_window(self.window_origin, point)
    }

    /// Converts a rectangle in logical pixels relative to the canvas into window coordinates.
    #[must_use]
    pub fn view_rect_to_window(&self, rect: ViewRect) -> Bounds<Pixels> {
        super::paint::view_rect_to_window(self.window_origin, rect)
    }
}

pub type MiniMapOverlayPainter<S> = dyn Fn(&S, &MiniMapPaintContext, &mut Window);

pub(crate) fn local_rect(origin: Point<Pixels>, rect: Bounds<Pixels>) -> ViewRect {
    ViewRect::new(
        super::paint::window_to_view(origin, rect.origin),
        ViewSize::new(rect.size.width.as_f32(), rect.size.height.as_f32()),
    )
}

/// Paints each layer inside the canvas clip using the current frame's transform.
pub type CanvasLayerPainter<S> = Rc<dyn Fn(&Entity<S>, &CanvasPaintContext, &mut Window, &mut App)>;

/// Wraps a closure as a [`CanvasLayerPainter`].
#[must_use]
pub fn canvas_layer_painter<S, F>(paint: F) -> CanvasLayerPainter<S>
where
    S: 'static,
    F: Fn(&Entity<S>, &CanvasPaintContext, &mut Window, &mut App) + 'static,
{
    Rc::new(paint)
}

pub(crate) type RecordedPortBounds = (PortId, HandlePosition, Bounds<Pixels>);

/// Per-node collector populated during `prepaint` for port elements wrapped via
/// [`NodeRenderContext::track_port`] or reported via [`NodeRenderContext::record_port_bounds`].
#[derive(Debug, Default, Clone)]
pub(crate) struct PortRecorder {
    entries: Rc<RefCell<Vec<RecordedPortBounds>>>,
}

impl PortRecorder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn record(&self, port: PortId, side: HandlePosition, bounds: Bounds<Pixels>) {
        self.entries.borrow_mut().push((port, side, bounds));
    }

    pub(crate) fn take(&self) -> Vec<RecordedPortBounds> {
        std::mem::take(&mut *self.entries.borrow_mut())
    }
}

// Native hitboxes honor clipping and occlusion even when a nested widget consumes
// the bubble event before it reaches the canvas.
#[derive(Clone, Default, Debug)]
pub(crate) struct InputRegions {
    pub(crate) wheel: Rc<RefCell<Vec<HitboxId>>>,
    pub(crate) pinch: Rc<RefCell<Vec<HitboxId>>>,
}

impl InputRegions {
    fn marker(ids: &Rc<RefCell<Vec<HitboxId>>>) -> impl IntoElement {
        let ids = ids.clone();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal).id,
            move |_, id, _, _| ids.borrow_mut().push(id),
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

/// Per-frame context passed to a [`NodeRenderer`] for every mounted card or container.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct NodeRenderContext {
    pub(crate) accessible_label: Option<String>,
    pub item: NodeLayoutItem,
    pub zoom: f32,
    pub viewport: ViewportTransform,
    pub selected_count: usize,
    /// `true` for every visually translated node (drag roots plus carried subtrees/members).
    pub is_dragged: bool,
    /// `true` strictly for explicitly dragged root nodes (excludes carried followers).
    pub is_drag_root: bool,
    /// `true` while the camera is actively panning, animating, or inside a brief wheel/pinch/resize
    /// settle window so heavy cards can defer high-res thumbnails or expensive relayouts.
    pub is_viewport_moving: bool,
    pub is_camera_active: bool,
    pub is_viewport_settling: bool,
    pub can_drag: bool,
    pub can_resize: bool,
    pub is_locked: bool,
    pub(crate) skip_ports: bool,
    is_zooming: bool,
    is_panning: bool,
    settled_zoom: f32,
    zoom_scale_ratio: f32,
    pub drop_intent: Option<DropIntent>,
    /// Populated while the user is dragging or arming a connection wire anywhere on the canvas.
    pub active_connection: Option<ConnectionPreview>,
    /// Side of the native connect handle currently under the pointer on this node.
    pub hovered_connect_side: Option<HandlePosition>,
    /// Whether the live wire is targeting this node, including rejected targets.
    pub is_connection_target: bool,
    hovered_port: Option<PortId>,
    port_compat: Rc<FxHashMap<PortId, bool>>,
    port_recorder: PortRecorder,
    selection_highlight: Hsla,
    press_over_child: Rc<Cell<bool>>,
    input_regions: InputRegions,
    editing: bool,
}

pub(crate) struct NodeRenderInputs<'a> {
    pub viewport: ViewportTransform,
    pub presentation: &'a jellyflow::InteractionPresentation,
    pub selected_count: usize,
    pub viewport_settle_pending: bool,
    pub port_compat: Rc<FxHashMap<PortId, bool>>,
    pub port_recorder: PortRecorder,
    pub selection_highlight: Hsla,
    pub press_over_child: Rc<Cell<bool>>,
    pub input_regions: InputRegions,
    pub editing_node: Option<NodeId>,
}

impl NodeRenderContext {
    /// Declare the semantic title of this mounted card using [node_renderer_mut].
    pub fn set_accessible_label(&mut self, label: impl Into<String>) {
        self.accessible_label = Some(label.into());
    }

    /// The title supplied by the host, before adding selection and fold information.
    #[must_use]
    pub fn accessible_label(&self) -> Option<&str> {
        self.accessible_label.as_deref()
    }

    #[must_use]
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

    #[must_use]
    pub const fn is_connection_target(&self) -> bool {
        self.is_connection_target
    }

    pub(crate) fn new(item: NodeLayoutItem, inputs: NodeRenderInputs<'_>) -> Self {
        let NodeRenderInputs {
            viewport,
            presentation,
            selected_count,
            viewport_settle_pending,
            port_compat,
            port_recorder,
            selection_highlight,
            press_over_child,
            input_regions,
            editing_node,
        } = inputs;
        let active_connection = presentation.connection_preview.clone();
        Self {
            accessible_label: None,
            is_camera_active: presentation.is_camera_active,
            is_viewport_settling: presentation.is_viewport_settling,
            can_drag: item.can_drag,
            can_resize: item.can_resize,
            is_locked: item.locked,
            skip_ports: false,
            item,
            zoom: viewport.zoom,
            viewport,
            selected_count,
            is_dragged: presentation.dragging_nodes.contains(&item.id),
            is_drag_root: presentation.drag_roots.contains(&item.id),
            is_viewport_moving: presentation.is_viewport_moving || viewport_settle_pending,
            is_zooming: presentation.is_zooming(),
            is_panning: presentation.is_panning(),
            settled_zoom: presentation.settled_zoom(),
            zoom_scale_ratio: presentation.zoom_scale_ratio(),
            drop_intent: presentation
                .drop_preview
                .filter(|drop| drop.target_node == Some(item.id))
                .map(|drop| drop.intent),
            hovered_connect_side: match presentation.hovered_target {
                jellyflow::HitTarget::Connect(node, side) if node == item.id => Some(side),
                _ => None,
            },
            hovered_port: presentation
                .hovered_port
                .filter(|_| presentation.hovered_node == Some(item.id)),
            is_connection_target: active_connection
                .as_ref()
                .and_then(|c| c.target.as_ref())
                .is_some_and(|(endpoint, _)| endpoint.node == item.id),
            active_connection,
            port_compat,
            port_recorder,
            selection_highlight,
            press_over_child,
            input_regions,
            editing: editing_node == Some(item.id),
        }
    }

    #[must_use]
    pub const fn lod(&self) -> NodeLod {
        self.item.lod
    }

    #[must_use]
    pub const fn is_zooming(&self) -> bool {
        self.is_zooming
    }

    #[must_use]
    pub const fn is_panning(&self) -> bool {
        self.is_panning
    }

    #[must_use]
    pub const fn is_viewport_moving(&self) -> bool {
        self.is_viewport_moving
    }

    #[must_use]
    pub const fn settled_zoom(&self) -> f32 {
        self.settled_zoom
    }

    #[must_use]
    pub const fn zoom_scale_ratio(&self) -> f32 {
        self.zoom_scale_ratio
    }

    #[must_use]
    pub fn is_measuring_canonical(&self) -> bool {
        self.item.accepts_canonical_measurement()
    }

    #[must_use]
    pub fn scale_px(&self, canvas_px: f32) -> f32 {
        canvas_px * self.zoom
    }

    #[must_use]
    pub fn scale_clamped(&self, canvas_px: f32, min_px: f32, max_px: f32) -> f32 {
        let minimum = if min_px.is_finite() {
            min_px.max(0.0)
        } else {
            0.0
        };
        let maximum = if max_px.is_finite() {
            max_px.max(minimum)
        } else {
            f32::MAX
        };
        self.scale_px(canvas_px).max(minimum).min(maximum)
    }

    /// Scales a logical font size within screen-space limits (matching `jellyflow-egui`).
    #[must_use]
    pub fn font_px(&self, base_px: f32, min_px: f32, max_px: f32) -> f32 {
        self.scale_clamped(base_px, min_px, max_px)
    }

    /// Rounds zoom to the nearest positive step; invalid steps leave zoom unchanged.
    #[must_use]
    pub fn quantized_zoom(&self, step: f32) -> f32 {
        if step.is_finite() && step > 0.0 {
            ((f64::from(self.zoom) / f64::from(step)).round().max(1.0) * f64::from(step)) as f32
        } else {
            self.zoom
        }
    }

    #[must_use]
    pub fn fits_screen_px(&self, min_w: f32, min_h: f32) -> bool {
        self.item.screen_size.width >= min_w && self.item.screen_size.height >= min_h
    }

    #[must_use]
    pub const fn selected_count(&self) -> usize {
        self.selected_count
    }

    #[must_use]
    pub const fn drop_intent(&self) -> Option<DropIntent> {
        self.drop_intent
    }

    #[must_use]
    pub const fn active_connection(&self) -> Option<&ConnectionPreview> {
        self.active_connection.as_ref()
    }

    #[must_use]
    pub const fn id(&self) -> NodeId {
        self.item.id
    }

    #[must_use]
    pub const fn is_drop_target(&self) -> bool {
        self.drop_intent.is_some()
    }

    /// Returns the view-scoped emphasis tier (`Normal`, `Highlighted`, or `Dimmed`) for this card.
    #[must_use]
    pub const fn emphasis(&self) -> NodeEmphasis {
        self.item.emphasis
    }

    /// Returns `true` if this node has at least one branch child (convenient for rendering an
    /// expanded collapse button without querying the graph store).
    #[must_use]
    pub const fn has_branch_children(&self) -> bool {
        self.item.has_branch_children
    }

    /// Whether the current interaction policy allows this card to be dragged.
    #[must_use]
    pub const fn can_drag(&self) -> bool {
        self.can_drag
    }

    #[must_use]
    pub const fn can_resize(&self) -> bool {
        self.can_resize
    }

    #[must_use]
    pub const fn is_camera_active(&self) -> bool {
        self.is_camera_active
    }

    #[must_use]
    pub const fn is_viewport_settling(&self) -> bool {
        self.is_viewport_settling
    }

    /// Keep the last measured ports while asynchronous content is unavailable.
    pub fn skip_port_measurement(&mut self) {
        self.skip_ports = true;
    }

    #[must_use]
    /// Authored lock state, independent of the current drag and resize policy.
    pub const fn is_locked(&self) -> bool {
        self.item.locked
    }

    /// Whether the host has entered inline edit mode for this node.
    #[must_use]
    pub const fn is_editing(&self) -> bool {
        self.editing
    }

    /// Whether this node carries the application's bypass flag.
    #[must_use]
    pub const fn is_muted(&self) -> bool {
        self.item.muted
    }

    /// Returns `true` when a connection wire is currently active on the canvas.
    #[must_use]
    pub const fn is_connecting(&self) -> bool {
        self.active_connection.is_some()
    }

    /// Returns live compatibility for `port` against the currently dragged connection wire:
    /// - `None`: no connection active, or `port` is the source endpoint being dragged from.
    /// - `Some(true)`: valid target (highlight/expand slot).
    /// - `Some(false)`: rejected by policy, cycles, capacity, or custom validator (dim slot).
    #[must_use]
    pub fn port_compatibility(&self, port: PortId) -> Option<bool> {
        self.port_compat.get(&port).copied()
    }

    /// Manually records the window-space `bounds` of a port handle rendered inside this node.
    ///
    /// Prefer [`Self::track_port`] when rendering ports as GPUI elements so bounds are captured
    /// automatically during `prepaint` before Phase B edge routing.
    pub fn record_port_bounds(&self, port: PortId, side: HandlePosition, bounds: Bounds<Pixels>) {
        self.port_recorder.record(port, side, bounds);
    }

    /// Wraps a port element so its exact post-layout bounds are flushed into
    /// `CanvasView::set_node_geometry` before Phase B edge routing on the same frame.
    #[must_use]
    pub fn track_port(
        &self,
        port: PortId,
        side: HandlePosition,
        element: impl IntoElement,
    ) -> AnyElement {
        let recorder = self.port_recorder.clone();
        div()
            .child(
                canvas(
                    move |bounds, _, _| recorder.record(port, side, bounds),
                    |_, (), _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(element)
            .into_any_element()
    }

    /// Wraps an interactive child inside a node card (buttons, clickable tags, sliders, inputs)
    /// so primary pointer presses operate the child instead of dragging the parent card.
    ///
    /// Automatically yields to canvas-wide Space-pan, Pan, Cut, and Lasso gestures.
    #[must_use]
    pub fn nodrag(&self, element: impl IntoElement) -> AnyElement {
        let press_over_child = self.press_over_child.clone();
        div()
            .on_mouse_down(MouseButton::Left, move |_, _, _| press_over_child.set(true))
            .child(element)
            .into_any_element()
    }

    /// Wraps a scrollable inner region inside a node card so wheel events scroll that region
    /// instead of zooming or panning the enclosing canvas.
    #[must_use]
    pub fn nowheel(&self, element: impl IntoElement) -> AnyElement {
        div()
            .child(InputRegions::marker(&self.input_regions.wheel))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(element)
            .into_any_element()
    }

    /// Keeps pinch gestures started here with the child without blocking wheel input.
    #[must_use]
    pub fn nopinch(&self, element: impl IntoElement) -> AnyElement {
        div()
            .child(InputRegions::marker(&self.input_regions.pinch))
            .on_pinch(|_, _, cx| cx.stop_propagation())
            .child(element)
            .into_any_element()
    }

    /// Color for native text selection rendered within this card.
    #[must_use]
    pub const fn selection_highlight(&self) -> Hsla {
        self.selection_highlight
    }
}

/// Callback rendering one node (at `Full`, `Compact`, or `Overview` LOD) into an unstyled GPUI
/// element.
pub type NodeRenderer<S> =
    Rc<dyn Fn(&Entity<S>, &mut NodeRenderContext, &mut Window, &mut App) -> AnyElement>;

/// Wraps a closure as a [`NodeRenderer`].
#[must_use]
pub fn node_renderer<S, F, E>(render: F) -> NodeRenderer<S>
where
    S: 'static,
    F: Fn(&Entity<S>, &NodeRenderContext, &mut Window, &mut App) -> E + 'static,
    E: IntoElement,
{
    Rc::new(move |source, ctx, window, cx| render(source, ctx, window, cx).into_any_element())
}

/// Render a card and supply per-frame metadata such as its accessible title.
#[must_use]
pub fn node_renderer_mut<S, F, E>(render: F) -> NodeRenderer<S>
where
    S: 'static,
    F: Fn(&Entity<S>, &mut NodeRenderContext, &mut Window, &mut App) -> E + 'static,
    E: IntoElement,
{
    Rc::new(move |source, ctx, window, cx| render(source, ctx, window, cx).into_any_element())
}

/// A separately measured element mounted on the final card border.
/// Only foreground elements participate in canvas hit testing.
pub struct NodeAdornment {
    pub slot: u32,
    pub placement: jellyflow::AdornmentPlacement,
    pub layer: jellyflow::NodeLayer,
    pub interactive: bool,
    pub element: AnyElement,
}

/// Final geometry of a visible card. Check item.lod to omit details at low zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct NodeAdornmentContext {
    /// The hovered adornment on this node, if any.
    pub hovered_slot: Option<u32>,
    pub item: NodeLayoutItem,
    pub zoom: f32,
    pub viewport: ViewportTransform,
    pub hull_top_right: Option<ViewPoint>,
}

impl NodeAdornmentContext {
    #[must_use]
    pub const fn is_slot_hovered(&self, slot: u32) -> bool {
        matches!(self.hovered_slot, Some(hovered) if hovered == slot)
    }
}

pub type NodeAdornmentRenderer<S> =
    Rc<dyn Fn(&Entity<S>, &NodeAdornmentContext, &mut Window, &mut App) -> Vec<NodeAdornment>>;

#[must_use]
pub fn node_adornment_renderer<S: 'static>(
    render: impl Fn(&Entity<S>, &NodeAdornmentContext, &mut Window, &mut App) -> Vec<NodeAdornment>
    + 'static,
) -> NodeAdornmentRenderer<S> {
    Rc::new(render)
}

/// Per-frame context passed to an optional [`EdgeLabelRenderer`] for every visible edge label
/// anchor resolved after Phase B post-flush routing.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EdgeLabelRenderContext {
    pub item: EdgeLabelItem,
    /// True only for the exact label slot receiving an attachment.
    pub attach_target: bool,
    pub tangent: CanvasPoint,
    pub kind: EdgeKind,
    pub label: Option<String>,
    pub zoom: f32,
}

/// Optional callback rendering an edge label pill or badge centered at `item.screen_pos`.
pub type EdgeLabelRenderer<S> =
    Rc<dyn Fn(&Entity<S>, &EdgeLabelRenderContext, &mut Window, &mut App) -> AnyElement>;

/// Wraps a closure as an [`EdgeLabelRenderer`].
#[must_use]
pub fn edge_label_renderer<S, F, E>(render: F) -> EdgeLabelRenderer<S>
where
    S: 'static,
    F: Fn(&Entity<S>, &EdgeLabelRenderContext, &mut Window, &mut App) -> E + 'static,
    E: IntoElement,
{
    Rc::new(move |source, ctx, window, cx| render(source, ctx, window, cx).into_any_element())
}

/// Frame context for screen-space chrome above the visible selection.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SelectionOverlayContext {
    pub bounds: ViewRect,
    /// The current node selection, including selected nodes outside the viewport.
    pub selected_nodes: Vec<NodeId>,
    pub zoom: f32,
}

/// Optional callback rendering an overlay above the selection's screen-space bounds.
pub type SelectionOverlayRenderer<S> =
    Rc<dyn Fn(&Entity<S>, &SelectionOverlayContext, &mut Window, &mut App) -> AnyElement>;

/// Wraps a closure as a [`SelectionOverlayRenderer`].
#[must_use]
pub fn selection_overlay_renderer<S, F, E>(render: F) -> SelectionOverlayRenderer<S>
where
    S: 'static,
    F: Fn(&Entity<S>, &SelectionOverlayContext, &mut Window, &mut App) -> E + 'static,
    E: IntoElement,
{
    Rc::new(move |source, ctx, window, cx| render(source, ctx, window, cx).into_any_element())
}

/// Frame context for screen-space chrome on the hovered card.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct NodeHoverChromeContext {
    pub item: NodeLayoutItem,
    pub zoom: f32,
}

/// Optional callback rendering chrome at the top-right of the hovered card's screen rectangle.
pub type NodeHoverChromeRenderer<S> =
    Rc<dyn Fn(&Entity<S>, &NodeHoverChromeContext, &mut Window, &mut App) -> AnyElement>;

/// Wraps a closure as a [`NodeHoverChromeRenderer`].
#[must_use]
pub fn node_hover_chrome_renderer<S, F, E>(render: F) -> NodeHoverChromeRenderer<S>
where
    S: 'static,
    F: Fn(&Entity<S>, &NodeHoverChromeContext, &mut Window, &mut App) -> E + 'static,
    E: IntoElement,
{
    Rc::new(move |source, ctx, window, cx| render(source, ctx, window, cx).into_any_element())
}

/// Frame context for a screen-space action on the hovered edge.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeHoverActionContext {
    pub edge: EdgeId,
    pub screen_pos: ViewPoint,
    pub zoom: f32,
}

/// Optional action at an authored edge's label point. Derived branches have no edge row
/// and expose their child ID through structural hit targets and selection instead.
pub type EdgeHoverActionRenderer<S> =
    Rc<dyn Fn(&Entity<S>, &EdgeHoverActionContext, &mut Window, &mut App) -> AnyElement>;

/// Wraps a closure as an [`EdgeHoverActionRenderer`].
#[must_use]
pub fn edge_hover_action_renderer<S, F, E>(render: F) -> EdgeHoverActionRenderer<S>
where
    S: 'static,
    F: Fn(&Entity<S>, &EdgeHoverActionContext, &mut Window, &mut App) -> E + 'static,
    E: IntoElement,
{
    Rc::new(move |source, ctx, window, cx| render(source, ctx, window, cx).into_any_element())
}

/// Frame context passed to a [`DropPreviewRenderer`] while dragging cards or external payloads.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DropPreviewRenderContext {
    pub preview: DropPreview,
    pub viewport: ViewportTransform,
    pub viewport_size: ViewSize,
    pub zoom: f32,
    /// Explicitly dragged root nodes (empty during external drags).
    pub drag_roots: Vec<NodeId>,
    /// All visually translated nodes including carried subtrees/members (empty during external drags).
    pub dragging_nodes: Vec<NodeId>,
    /// Active external drag payload identifier, if an external drag owns this preview.
    pub external_payload_id: Option<String>,
    /// Target card or container bounds in canvas-local screen pixels, when present.
    pub target_screen_rect: Option<ViewRect>,
    /// Active side-badge bounds in canvas-local screen pixels, when present.
    pub badge_screen_rect: Option<ViewRect>,
    /// Exact painted label bounds in canvas-local logical pixels for a label attachment.
    pub attach_label_rect: Option<ViewRect>,
}

impl DropPreviewRenderContext {
    /// Projects a canvas-space point into canvas-local screen pixels.
    #[must_use]
    pub fn canvas_to_view(&self, point: CanvasPoint) -> Option<ViewPoint> {
        self.viewport.screen_point_for_canvas(point)
    }

    /// Projects a canvas-space rectangle into canvas-local screen pixels.
    #[must_use]
    pub fn canvas_rect_to_view(&self, rect: CanvasRect) -> Option<ViewRect> {
        rect.to_view_rect(self.viewport)
    }

    /// Projects any populated left/right external side badges into canvas-local screen pixels.
    #[must_use]
    pub fn side_badge_screen_rects(&self) -> Vec<(DropSideBadge, ViewRect)> {
        self.preview
            .side_badges_iter()
            .filter_map(|badge| Some((badge, self.canvas_rect_to_view(badge.rect)?)))
            .collect()
    }
}

/// Visual overlay returned by a [`DropPreviewRenderer`], positioned over the full canvas viewport.
pub struct DropPreviewOverlay {
    pub element: AnyElement,
    /// When `true` (default), paints Jellyflow's built-in vector drop preview behind `element`.
    /// Set to `false` to replace the built-in drop preview completely.
    pub show_default_preview: bool,
}

impl DropPreviewOverlay {
    /// Paints `element` on top of the built-in vector drop highlight.
    #[must_use]
    pub fn augment(element: impl IntoElement) -> Self {
        Self {
            element: element.into_any_element(),
            show_default_preview: true,
        }
    }

    /// Replaces the built-in vector drop highlight with `element`.
    #[must_use]
    pub fn replace(element: impl IntoElement) -> Self {
        Self {
            element: element.into_any_element(),
            show_default_preview: false,
        }
    }
}

/// Optional callback augmenting or replacing the live semantic drop preview overlay during both
/// internal card drags and external drags.
pub type DropPreviewRenderer<S> = Rc<
    dyn Fn(
        &Entity<S>,
        &DropPreviewRenderContext,
        &mut Window,
        &mut App,
    ) -> Option<DropPreviewOverlay>,
>;

/// Wraps a closure as a [`DropPreviewRenderer`].
#[must_use]
pub fn drop_preview_renderer<S, F>(render: F) -> DropPreviewRenderer<S>
where
    S: 'static,
    F: Fn(
            &Entity<S>,
            &DropPreviewRenderContext,
            &mut Window,
            &mut App,
        ) -> Option<DropPreviewOverlay>
        + 'static,
{
    Rc::new(render)
}

/// Additional stroke behind an edge. Width is added to the full stroke width.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeHalo {
    pub color: Hsla,
    pub width_px: f32,
}

impl EdgeHalo {
    #[must_use]
    pub const fn new(color: Hsla) -> Self {
        Self {
            color,
            width_px: 5.5,
        }
    }

    #[must_use]
    pub const fn with_color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }

    #[must_use]
    pub const fn with_width(mut self, width_px: f32) -> Self {
        self.width_px = width_px;
        self
    }
}

/// Visual override for an edge, summary bracket, or live wire.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeStyle {
    /// Alpha multiplier for the entire wire, including halos and markers (default 1.0).
    pub opacity: f32,
    /// Overrides the primary stroke color, or the source end of a gradient.
    pub color: Option<Hsla>,
    /// Optional target-end color for smooth source→target type-cast gradients.
    pub gradient_end_color: Option<Hsla>,
    /// Overrides the base stroke width in screen pixels at zoom 1.0.
    pub width: Option<f32>,
    /// A positive target width enables a tapered ribbon.
    pub end_width: Option<f32>,
    /// Custom halo; zero width suppresses the role's default halo.
    pub halo: Option<EdgeHalo>,
    pub cap: StrokeCap,
    pub source_marker: Option<EdgeMarkerKind>,
    pub target_marker: Option<EdgeMarkerKind>,
    pub marker_scale: Option<f32>,
    pub marker_color: Option<Hsla>,
    /// Overrides the shared marker color at the source end.
    pub source_marker_color: Option<Hsla>,
    /// Overrides the shared marker color at the target end.
    pub target_marker_color: Option<Hsla>,
    /// Distance to trim along the path from its source, in logical pixels.
    pub source_backoff_px: f32,
    /// Distance to trim along the path from its target, in logical pixels.
    pub target_backoff_px: f32,
    /// Explicit dash and gap lengths. A zero pattern forces a solid stroke.
    pub dash_pattern: Option<(f32, f32)>,
    /// Clear the stroke under measured labels, with extra space in logical pixels.
    pub label_knockout_padding_px: Option<f32>,
    /// Enables smooth marching-dash flow animation along the wire.
    pub animated: bool,
    /// Flow animation speed in screen pixels per second (default `36.0`).
    pub speed: f32,
}

impl Default for EdgeStyle {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            color: None,
            gradient_end_color: None,
            width: None,
            end_width: None,
            halo: None,
            cap: StrokeCap::Round,
            source_marker: None,
            target_marker: None,
            marker_scale: None,
            marker_color: None,
            source_marker_color: None,
            target_marker_color: None,
            source_backoff_px: 0.0,
            target_backoff_px: 0.0,
            dash_pattern: None,
            label_knockout_padding_px: None,
            animated: false,
            speed: 36.0,
        }
    }
}

impl EdgeStyle {
    #[must_use]
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Negative or non-finite padding disables knockout.
    #[must_use]
    pub fn with_label_knockout(mut self, padding_px: f32) -> Self {
        self.label_knockout_padding_px =
            (padding_px.is_finite() && padding_px >= 0.).then_some(padding_px);
        self
    }

    #[must_use]
    pub const fn with_taper(mut self, start_width_px: f32, end_width_px: f32) -> Self {
        self.width = Some(start_width_px);
        self.end_width = Some(end_width_px);
        self
    }

    #[must_use]
    pub const fn with_halo(mut self, halo: EdgeHalo) -> Self {
        self.halo = Some(halo);
        self
    }

    #[must_use]
    pub const fn without_halo(mut self) -> Self {
        self.halo = Some(EdgeHalo::new(Hsla::transparent_black()).with_width(0.0));
        self
    }

    #[must_use]
    pub const fn with_endpoint_backoff(mut self, source_px: f32, target_px: f32) -> Self {
        self.source_backoff_px = source_px;
        self.target_backoff_px = target_px;
        self
    }

    #[must_use]
    pub const fn with_cap(mut self, value: StrokeCap) -> Self {
        self.cap = value;
        self
    }

    #[must_use]
    pub const fn with_source_marker(mut self, value: EdgeMarkerKind) -> Self {
        self.source_marker = Some(value);
        self
    }

    #[must_use]
    pub const fn with_target_marker(mut self, value: EdgeMarkerKind) -> Self {
        self.target_marker = Some(value);
        self
    }

    #[must_use]
    pub const fn with_marker_scale(mut self, value: f32) -> Self {
        self.marker_scale = Some(value);
        self
    }

    #[must_use]
    pub const fn with_marker_color(mut self, value: Hsla) -> Self {
        self.marker_color = Some(value);
        self
    }

    #[must_use]
    pub const fn with_source_marker_color(mut self, color: Hsla) -> Self {
        self.source_marker_color = Some(color);
        self
    }

    #[must_use]
    pub const fn with_target_marker_color(mut self, color: Hsla) -> Self {
        self.target_marker_color = Some(color);
        self
    }

    #[must_use]
    pub const fn with_color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    #[must_use]
    pub const fn with_gradient(mut self, source_color: Hsla, target_color: Hsla) -> Self {
        self.color = Some(source_color);
        self.gradient_end_color = Some(target_color);
        self
    }

    #[must_use]
    pub const fn with_width(mut self, width_px: f32) -> Self {
        self.width = Some(width_px);
        self
    }

    #[must_use]
    pub const fn with_dashed(mut self, dash_px: f32, gap_px: f32) -> Self {
        self.dash_pattern = Some((dash_px, gap_px));
        self
    }

    #[must_use]
    pub const fn with_solid(mut self) -> Self {
        self.dash_pattern = Some((0.0, 0.0));
        self
    }

    #[must_use]
    pub const fn with_animated(mut self, animated: bool) -> Self {
        self.animated = animated;
        self
    }

    #[must_use]
    pub const fn with_speed(mut self, speed_px_per_sec: f32) -> Self {
        self.speed = speed_px_per_sec;
        self
    }
}

/// Target passed to [`EdgeStyleResolver`] for an edge, summary bracket, or live wire.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "The resolver borrows a single temporary target per edge, so boxing would allocate on preview frames."
)]
pub enum EdgeStyleTarget {
    Edge {
        /// Stable identity for both authored edges and branch-derived connectors.
        view_edge: ViewEdgeId,
        source: NodeId,
        target: NodeId,
        effective_source: NodeId,
        effective_target: NodeId,
        branch_depth: u16,
        root_branch: Option<NodeId>,
        kind: EdgeKind,
        selected: bool,
        hovered: bool,
        proxied: bool,
        marked_for_cut: bool,
        splice_target: bool,
        emphasis: NodeEmphasis,
    },
    /// Paint-only connector owned by the summary node.
    SummaryBracket {
        summary_node: NodeId,
        parent: NodeId,
        branch_depth: u16,
        root_branch: Option<NodeId>,
        selected: bool,
        hovered: bool,
        emphasis: NodeEmphasis,
    },
    ConnectionPreview(ConnectionPreview),
}

impl EdgeStyleTarget {
    #[must_use]
    pub const fn authored_edge(&self) -> Option<EdgeId> {
        match self {
            Self::Edge {
                view_edge: ViewEdgeId::Authored(id),
                ..
            } => Some(*id),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_derived_structural(&self) -> bool {
        matches!(
            self,
            Self::Edge {
                view_edge: ViewEdgeId::Structural(_),
                ..
            }
        )
    }
}

/// Like [EdgeStyleResolver], with the core's resolved visual role for each edge.
/// Summary brackets and connection previews have no edge role. Attachment targets
/// carry the exact label slot, or no slot when the pointer is over the wire.
pub type EdgeVisualStyleResolver<S> =
    Rc<dyn Fn(&Entity<S>, &EdgeStyleTarget, Option<jellyflow::EdgeVisualRole>, &App) -> EdgeStyle>;

/// Optional callback customizing per-edge colors, gradients, widths, dashes, and flow animation
/// (e.g. coloring Shader Graph wires by port data type).
pub type EdgeStyleResolver<S> = Rc<dyn Fn(&Entity<S>, &EdgeStyleTarget, &App) -> EdgeStyle>;

/// Wraps a closure as an [`EdgeStyleResolver`].
#[must_use]
pub fn edge_style_resolver<S, F>(resolve: F) -> EdgeStyleResolver<S>
where
    S: 'static,
    F: Fn(&Entity<S>, &EdgeStyleTarget, &App) -> EdgeStyle + 'static,
{
    Rc::new(resolve)
}

/// Custom per-node minimap fill/border colors returned by [`MiniMapStyleResolver`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct MiniMapNodeStyle {
    pub accent_bar: Option<Hsla>,
    pub fill: Option<Hsla>,
    pub border: Option<Hsla>,
}

impl MiniMapNodeStyle {
    #[must_use]
    pub const fn with_accent_bar(mut self, color: Hsla) -> Self {
        self.accent_bar = Some(color);
        self
    }

    #[must_use]
    pub const fn with_fill(mut self, color: Hsla) -> Self {
        self.fill = Some(color);
        self
    }

    #[must_use]
    pub const fn with_border(mut self, color: Hsla) -> Self {
        self.border = Some(color);
        self
    }
}

/// Target passed to [`MiniMapStyleResolver`] for each visible node or backdrop container in the
/// minimap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MiniMapNodeTarget {
    pub node: NodeId,
    pub selected: bool,
    pub is_container: bool,
    pub emphasis: NodeEmphasis,
}

/// Optional borrow-safe callback customizing per-node colors in the interactive minimap
/// (for example, semantic mindmap branch accents or Shader Graph category colors).
pub type MiniMapStyleResolver<S> =
    Rc<dyn Fn(&Entity<S>, &MiniMapNodeTarget, &App) -> MiniMapNodeStyle>;

/// Wraps a closure as a [`MiniMapStyleResolver`].
#[must_use]
pub fn minimap_style_resolver<S, F>(resolve: F) -> MiniMapStyleResolver<S>
where
    S: 'static,
    F: Fn(&Entity<S>, &MiniMapNodeTarget, &App) -> MiniMapNodeStyle + 'static,
{
    Rc::new(resolve)
}

/// Viewport-aware LRU cache for stateful GPUI card views (`Entity<V>`).
///
/// Keeps recently visible, selected, focused, and explicitly pinned node views mounted while
/// evicting distant offscreen entries once the cache exceeds `capacity`, preventing entity bloat
/// on 5,000+ node graphs.
#[derive(Debug)]
pub struct NodeViewCache<V: 'static> {
    document: Option<jellyflow::DocumentKey>,
    capacity: usize,
    entries: FxHashMap<NodeId, Entity<V>>,
    lru: VecDeque<NodeId>,
    pinned: FxHashSet<NodeId>,
}

impl<V: 'static> NodeViewCache<V> {
    /// Bind the cache before looking up a draft. Reloads invalidate pinned views too.
    pub fn sync_document(&mut self, document: jellyflow::DocumentKey) {
        if self.document.replace(document) != Some(document) {
            self.entries.clear();
            self.lru.clear();
            self.pinned.clear();
        }
    }

    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            document: None,
            capacity: capacity.max(16),
            entries: FxHashMap::default(),
            lru: VecDeque::new(),
            pinned: FxHashSet::default(),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Prevents `node` (e.g. an actively edited inline card) from being evicted.
    pub fn pin(&mut self, node: NodeId) {
        self.pinned.insert(node);
    }

    pub fn unpin(&mut self, node: NodeId) {
        self.pinned.remove(&node);
    }

    /// Returns an existing view entity for `node` or creates and caches a new one.
    pub fn get_or_insert_with(
        &mut self,
        node: NodeId,
        build: impl FnOnce() -> Entity<V>,
    ) -> Entity<V> {
        if let Some(existing) = self.entries.get(&node).cloned() {
            self.touch(node);
            return existing;
        }
        let entity = build();
        self.entries.insert(node, entity.clone());
        self.touch(node);
        entity
    }

    /// Evicts cold offscreen entities beyond `capacity`, preserving `protected` (visible/selected)
    /// and pinned nodes.
    pub fn evict_unprotected(&mut self, protected: &FxHashSet<NodeId>) {
        if self.entries.len() <= self.capacity {
            return;
        }
        let mut attempts = self.lru.len();
        while self.entries.len() > self.capacity && attempts > 0 {
            attempts -= 1;
            let Some(candidate) = self.lru.pop_front() else {
                break;
            };
            if protected.contains(&candidate) || self.pinned.contains(&candidate) {
                self.lru.push_back(candidate);
            } else {
                self.entries.remove(&candidate);
            }
        }
    }

    /// Drops entries whose nodes no longer exist in the graph.
    pub fn retain_nodes(&mut self, mut keep: impl FnMut(NodeId) -> bool) {
        self.entries.retain(|&id, _| keep(id));
        self.pinned.retain(|&id| self.entries.contains_key(&id));
        self.lru.retain(|&id| self.entries.contains_key(&id));
    }

    fn touch(&mut self, node: NodeId) {
        if let Some(idx) = self.lru.iter().position(|&id| id == node) {
            self.lru.remove(idx);
        }
        self.lru.push_back(node);
    }
}
