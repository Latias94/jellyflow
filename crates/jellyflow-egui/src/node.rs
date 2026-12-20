use egui::{Color32, Pos2, Rect, Response, Role, Sense, Ui, Vec2, WidgetInfo};
use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, DropCommitOutcome, DropPreview, DropRequest,
    EdgeAnchor, EdgeId, EdgeKind, EdgeLabelItem, EdgeMarkerKind, HandlePosition, MeasuredPort,
    MiniMapNodeRect, NodeEmphasis, NodeId, NodeLayoutItem, NodeLod, PortId, PortMeasurement,
    ViewEdgeId, ViewSize, ViewportTransform,
};
use rustc_hash::FxHashMap;

use crate::input::WidgetRegions;
use crate::paint::Projection;

/// Z-order layer for host-supplied world-space custom canvas drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CanvasPaintLayer {
    /// After the built-in background and grid, before backdrop containers (`z_index < 0`).
    BehindBackdrop,
    /// After backdrop containers, before edges and foreground nodes.
    AboveBackdrop,
    /// After foreground nodes and edge labels, before interaction overlays and minimap.
    AboveForeground,
}

/// Frame context passed to a [`CanvasLayerPainter`] during [`show`](crate::FlowCanvasState::show).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasPaintContext {
    pub layer: CanvasPaintLayer,
    /// Canvas bounds in egui screen points.
    pub rect: Rect,
    pub viewport: ViewportTransform,
    pub viewport_size: ViewSize,
    pub lod: NodeLod,
    /// World-space bounds of the full viewport, before clipping by the parent UI.
    pub visible_canvas: Option<CanvasRect>,
}

impl CanvasPaintContext {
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

    pub fn canvas_to_screen(&self, point: CanvasPoint) -> Option<Pos2> {
        self.projection().canvas(point)
    }

    pub fn canvas_rect_to_screen(&self, rect: CanvasRect) -> Option<Rect> {
        crate::paint::project_rect(self.projection(), rect)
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
    pub(crate) is_connection_target: bool,
    pub(crate) editing: bool,
    pub(crate) is_dragged: bool,
    pub(crate) is_drag_root: bool,
    pub(crate) is_viewport_moving: bool,
    pub(crate) suppress_text: bool,
    pub(crate) ports: PortMeasurement,
    pub(crate) widgets: WidgetRegions,
    pub(crate) accessible_label: Option<String>,
    pub(crate) compatibility: &'a dyn Fn(PortId) -> Option<bool>,
}

impl NodeRenderContext<'_> {
    pub const fn id(&self) -> NodeId {
        self.item.id
    }

    pub const fn emphasis(&self) -> NodeEmphasis {
        self.item.emphasis
    }

    pub const fn hovered_connect_side(&self) -> Option<HandlePosition> {
        self.hovered_connect_side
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
    /// without selecting or dragging the enclosing node card.
    pub fn nodrag(&mut self, rect: Rect) {
        self.widgets.push(rect, None, false);
    }

    /// Marks the full interactive hit area (`rect | interact_rect`) and widget ID of an egui
    /// [`Response`] as a `nodrag` region so clicks anywhere within egui's hit radius
    /// (`style.interaction.interact_radius`) never leak through to card selection or dragging.
    pub fn nodrag_response(&mut self, response: &Response) {
        self.widgets
            .push(response.interact_rect, Some(response.id), false);
    }

    /// Renders a non-selectable label inside a node card so drag-handle regions keep a normal
    /// pointer/grab cursor instead of misleadingly showing an I-beam text cursor.
    pub fn label(&self, ui: &mut Ui, text: impl Into<egui::WidgetText>) -> Response {
        ui.add(egui::Label::new(text).selectable(false))
    }

    /// Renders a text region governed by the canvas profile's `TextDragPolicy`. When the engine
    /// grants the gesture to egui, the user can select and copy characters from the label.
    pub fn selectable_text(&mut self, ui: &mut Ui, text: impl Into<egui::WidgetText>) -> Response {
        let resp = ui.add(egui::Label::new(text).selectable(!self.suppress_text));
        self.widgets.push(resp.interact_rect, Some(resp.id), true);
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
        let side_name = match side {
            HandlePosition::Left => "left",
            HandlePosition::Right => "right",
            HandlePosition::Top => "top",
            HandlePosition::Bottom => "bottom",
        };
        let a11y_label = match label.filter(|s| !s.is_empty()) {
            Some(name) => format!("{name}, {side_name} port"),
            None => format!("{side_name} port"),
        };
        resp.widget_info(|| {
            WidgetInfo::labeled(Role::Button, !self.item.locked, a11y_label.clone())
        });
        resp
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StrokeCap {
    #[default]
    Round,
    Butt,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeHalo {
    pub color: Color32,
    pub width_px: f32,
}

impl EdgeHalo {
    pub const fn new(color: Color32, width_px: f32) -> Self {
        Self { color, width_px }
    }
    pub const fn with_color(mut self, value: Color32) -> Self {
        self.color = value;
        self
    }

    pub const fn with_width_px(mut self, value: f32) -> Self {
        self.width_px = value;
        self
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct EdgeStyle {
    pub color: Option<Color32>,
    pub target_color: Option<Color32>,
    pub width: Option<f32>,
    pub end_width: Option<f32>,
    /// Inherit the selection/hover glow, suppress it, or supply a custom halo.
    pub halo: Option<Option<EdgeHalo>>,
    pub line_cap: Option<StrokeCap>,
    pub source_marker: Option<EdgeMarkerKind>,
    pub target_marker: Option<EdgeMarkerKind>,
    pub marker_scale: Option<f32>,
    pub marker_color: Option<Color32>,
    /// Overrides the shared marker color at the source.
    pub source_marker_color: Option<Color32>,
    /// Overrides the shared marker color at the target.
    pub target_marker_color: Option<Color32>,
    pub source_backoff_px: f32,
    pub target_backoff_px: f32,
    /// `None` inherits the canvas style, `Some(None)` forces a solid stroke.
    pub dash: Option<Option<(f32, f32)>>,
    pub animated: bool,
    pub speed: f32,
}

impl EdgeStyle {
    pub const fn with_taper(mut self, start_width: f32, end_width: f32) -> Self {
        self.width = Some(start_width);
        self.end_width = Some(end_width);
        self
    }

    pub const fn with_halo(mut self, halo: EdgeHalo) -> Self {
        self.halo = Some(Some(halo));
        self
    }
    pub const fn without_halo(mut self) -> Self {
        self.halo = Some(None);
        self
    }
    pub const fn with_endpoint_backoff(mut self, source_px: f32, target_px: f32) -> Self {
        self.source_backoff_px = source_px;
        self.target_backoff_px = target_px;
        self
    }

    pub const fn with_line_cap(mut self, value: StrokeCap) -> Self {
        self.line_cap = Some(value);
        self
    }

    pub const fn with_source_marker(mut self, value: EdgeMarkerKind) -> Self {
        self.source_marker = Some(value);
        self
    }

    pub const fn with_target_marker(mut self, value: EdgeMarkerKind) -> Self {
        self.target_marker = Some(value);
        self
    }

    pub const fn with_marker_scale(mut self, value: f32) -> Self {
        self.marker_scale = Some(value);
        self
    }

    pub const fn with_marker_color(mut self, value: Color32) -> Self {
        self.marker_color = Some(value);
        self
    }

    pub const fn with_source_marker_color(mut self, value: Color32) -> Self {
        self.source_marker_color = Some(value);
        self
    }

    pub const fn with_target_marker_color(mut self, value: Color32) -> Self {
        self.target_marker_color = Some(value);
        self
    }

    pub const fn with_color(mut self, color: Color32) -> Self {
        self.color = Some(color);
        self
    }

    pub const fn with_gradient(mut self, source: Color32, target: Color32) -> Self {
        self.color = Some(source);
        self.target_color = Some(target);
        self
    }

    pub const fn with_width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub const fn with_dash(mut self, dash: f32, gap: f32) -> Self {
        self.dash = Some(Some((dash, gap)));
        self
    }

    pub const fn with_solid(mut self) -> Self {
        self.dash = Some(None);
        self
    }

    pub const fn with_animated(mut self, speed: f32) -> Self {
        self.animated = true;
        self.speed = speed;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EdgeStyleTarget {
    Edge {
        view_edge: ViewEdgeId,
        source: NodeId,
        target: NodeId,
        effective_source: NodeId,
        effective_target: NodeId,
        branch_depth: u16,
        root_branch: Option<NodeId>,
        kind: EdgeKind,
        proxied: bool,
        marked_for_cut: bool,
        splice_target: bool,
        selected: bool,
        hovered: bool,
        emphasis: NodeEmphasis,
    },
    /// Paint-only bracket connecting a sibling range to its summary node.
    SummaryBracket {
        summary_node: NodeId,
        parent: NodeId,
        branch_depth: u16,
        root_branch: Option<NodeId>,
        selected: bool,
        hovered: bool,
        emphasis: NodeEmphasis,
    },
    Wire {
        from_port: Option<PortId>,
        target_port: Option<PortId>,
        kind: EdgeKind,
    },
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

    /// Branch-derived connectors have no backing graph edge.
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

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct MiniMapNodeStyle {
    pub fill: Option<Color32>,
    pub border: Option<Color32>,
    pub accent_bar: Option<Color32>,
}

impl MiniMapNodeStyle {
    pub const fn with_accent_bar(mut self, value: Color32) -> Self {
        self.accent_bar = Some(value);
        self
    }

    pub const fn with_fill(mut self, color: Color32) -> Self {
        self.fill = Some(color);
        self
    }

    pub const fn with_border(mut self, color: Color32) -> Self {
        self.border = Some(color);
        self
    }
}

pub type MiniMapNodeTarget = MiniMapNodeRect;
pub type NodeRenderer<'a, S> = dyn FnMut(&mut Ui, &S, &mut NodeRenderContext<'_>) + 'a;
pub type EdgeStyleResolver<'a, S> = dyn FnMut(&S, EdgeStyleTarget) -> EdgeStyle + 'a;
pub type MiniMapStyleResolver<'a, S> = dyn FnMut(&S, MiniMapNodeTarget) -> MiniMapNodeStyle + 'a;
pub type EdgeSpliceResolver<'a, S> =
    dyn FnMut(&S, EdgeId, NodeId) -> Option<(EdgeAnchor, EdgeAnchor)> + 'a;
pub type DropHandler<'a, S> = dyn FnMut(&mut S, DropRequest) -> DropCommitOutcome + 'a;
pub type DragPreviewHandler<'a, S> = dyn FnMut(&S, &CanvasView, &DropPreview, &[NodeId]) -> Option<FxHashMap<NodeId, CanvasPoint>>
    + 'a;
type OverlayRenderer<'a, S, T> = dyn FnMut(&mut Ui, &S, T) + 'a;

/// An overlay's extent in unzoomed screen points and its renderer. The canvas
/// positions and clips this box before invoking the renderer.
pub struct ScreenOverlay<'a, S: ?Sized, T> {
    pub(crate) size: Vec2,
    pub(crate) render: &'a mut OverlayRenderer<'a, S, T>,
}

impl<'a, S: ?Sized, T> ScreenOverlay<'a, S, T> {
    pub fn new(size: Vec2, render: &'a mut OverlayRenderer<'a, S, T>) -> Self {
        Self { size, render }
    }
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct EdgeLabelContext {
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
    pub selected_nodes: Vec<NodeId>,
    pub bounds: Rect,
    pub rect: Rect,
    pub zoom: f32,
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct NodeHoverChromeContext {
    pub item: NodeLayoutItem,
    pub rect: Rect,
    pub zoom: f32,
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct EdgeHoverActionContext {
    pub edge: EdgeId,
    pub screen_pos: Pos2,
    pub rect: Rect,
    pub zoom: f32,
}

/// Borrowed callbacks for one `show` call. Drop handlers run synchronously before
/// layout. Renderers see the resulting shared graph snapshot.
#[non_exhaustive]
pub struct FlowCanvasCallbacks<'a, S: ?Sized> {
    pub node: &'a mut NodeRenderer<'a, S>,
    pub paint_layer: Option<&'a mut CanvasLayerPainter<'a, S>>,
    pub edge_style: Option<&'a mut EdgeStyleResolver<'a, S>>,
    pub minimap_style: Option<&'a mut MiniMapStyleResolver<'a, S>>,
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
            paint_layer: None,
            edge_style: None,
            minimap_style: None,
            edge_splice: None,
            on_drop_handler: None,
            on_drag_preview: None,
            edge_label: None,
            selection_overlay: None,
            node_hover_chrome: None,
            edge_hover_action: None,
        }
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
