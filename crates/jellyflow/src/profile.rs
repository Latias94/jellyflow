//! Shared canvas presets and behavior settings.

use serde::{Deserialize, Serialize};

use crate::{
    CanvasRect, CanvasSize, ChildDropZoneMode, DropMergeMode, DropPolicy, EdgeKind, HandlePosition,
    InputBindings, InputPreset, MotionPreset, MotionProfile, RenderLayoutOptions, ViewInsets,
    ViewPoint, ViewSize, ViewportConstraints, ViewportTransform, ZoomRange, constrain_viewport,
};

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct GestureSettings {
    pub structural_edge_delete_detaches_branch: bool,
    pub double_click_timeout_secs: f64,
    pub double_click_slop_px: f32,
    pub node_drag_threshold_px: f32,
    pub connection_drag_threshold_px: f32,
    pub canvas_drag_threshold_px: f32,
    pub auto_pan_band_px: f32,
    pub auto_pan_speed_px_per_sec: f32,
    pub grid_snap: Option<CanvasSize>,
    pub alignment_snap_px: Option<f32>,
    pub nudge_step_canvas: f32,
    pub min_node_size: CanvasSize,
    pub carry_container_members: bool,
    pub carry_branch_subtree: bool,
    /// When `true` (default), holding `Alt` at pointer-down disables container/subtree carry so a
    /// single card can be detached in isolation. Set to `false` if hosts prefer `Alt` to act
    /// purely as a snap-bypass / merge modifier from the start of a drag.
    pub alt_disables_drag_carry: bool,
    /// Header height in canvas units. `None` allows dragging from the whole frame.
    pub container_drag_header_height: Option<f32>,
    pub container_drag_border_px: f32,
}

impl Default for GestureSettings {
    fn default() -> Self {
        Self {
            double_click_timeout_secs: 0.5,
            double_click_slop_px: 6.0,
            node_drag_threshold_px: 4.0,
            connection_drag_threshold_px: 4.0,
            canvas_drag_threshold_px: 5.0,
            auto_pan_band_px: 36.0,
            auto_pan_speed_px_per_sec: 420.0,
            grid_snap: None,
            alignment_snap_px: Some(6.0),
            nudge_step_canvas: 10.0,
            min_node_size: CanvasSize::new(120.0, 64.0),
            carry_container_members: true,
            carry_branch_subtree: false,
            alt_disables_drag_carry: true,
            structural_edge_delete_detaches_branch: false,
            container_drag_header_height: Some(36.0),
            container_drag_border_px: 8.0,
        }
    }
}

impl GestureSettings {
    /// Tests the top header and screen-pixel border of a draggable container.
    #[must_use]
    pub fn hits_container_drag_handle(
        self,
        rect: CanvasRect,
        view_pos: ViewPoint,
        viewport: ViewportTransform,
    ) -> bool {
        let Some(header) = self.container_drag_header_height else {
            return true;
        };
        let Some(pos) = view_pos.to_canvas_point(viewport) else {
            return false;
        };
        let header = if header.is_finite() {
            header.max(0.0)
        } else {
            0.0
        };
        let border = if self.container_drag_border_px.is_finite() {
            self.container_drag_border_px.max(0.0) / viewport.zoom
        } else {
            0.0
        };
        rect.contains_point(pos)
            && (pos.y <= rect.top() + header.max(border)
                || pos.x <= rect.left() + border
                || pos.x >= rect.right() - border
                || pos.y >= rect.bottom() - border)
    }
}

/// Optional magnetic stop for wheel and pinch zoom. Programmatic moves bypass it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ZoomDetent {
    /// Positive zoom ratio at the stop.
    pub target_zoom: f32,
    /// Relative half-width of the capture band.
    pub half_band: f32,
    /// Additional log-zoom travel needed to leave the stop.
    pub breakout_delta: f32,
}

impl ZoomDetent {
    #[must_use]
    pub const fn new(target_zoom: f32, half_band: f32, breakout_delta: f32) -> Self {
        Self {
            target_zoom,
            half_band,
            breakout_delta,
        }
    }
    #[must_use]
    pub const fn hundred_percent() -> Self {
        Self::new(1., 0.035, 0.08)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CameraSettings {
    pub zoom_detent: Option<ZoomDetent>,
    /// Optional zoom floor for focus operations that omit their own minimum.
    pub default_focus_min_zoom: Option<f32>,
    pub zoom_range: ZoomRange,
    pub constraints: ViewportConstraints,
    pub fit_view_padding_px: f32,
    pub safe_insets: ViewInsets,
}

impl Default for CameraSettings {
    fn default() -> Self {
        Self {
            zoom_detent: None,
            zoom_range: ZoomRange::default(),
            constraints: ViewportConstraints::unconstrained(),
            default_focus_min_zoom: None,
            fit_view_padding_px: 48.0,
            safe_insets: ViewInsets::ZERO,
        }
    }
}

impl CameraSettings {
    #[must_use]
    pub const fn with_zoom_detent(mut self, detent: Option<ZoomDetent>) -> Self {
        self.zoom_detent = detent;
        self
    }

    #[must_use]
    pub const fn with_default_focus_min_zoom(mut self, min_zoom: Option<f32>) -> Self {
        self.default_focus_min_zoom = min_zoom;
        self
    }

    #[must_use]
    pub fn with_safe_insets(mut self, insets: ViewInsets) -> Self {
        self.safe_insets = insets.sanitized();
        self
    }

    pub(crate) fn constrain(self, target: ViewportTransform) -> Option<ViewportTransform> {
        if !target.is_valid() {
            return None;
        }
        constrain_viewport(
            ViewportTransform {
                zoom: self.zoom_range.clamp(target.zoom),
                ..target
            },
            self.constraints,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConnectTriggerMode {
    DragOnly,
    ClickOrDrag,
    /// Emit a quick-create request for a node handle click, or drag a wire.
    ClickEmitOrDrag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EmptyWireDropPolicy {
    Cancel,
    EmitWireDrop,
    /// Disconnects an existing edge when a reconnect drag finishes over empty space.
    Disconnect,
}

/// How node perimeter connect handles choose their endpoint [`crate::EdgeAnchor`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NodeConnectAnchorMode {
    /// Floating nearest-side anchors for [`EdgeKind::Reference`], fixed side anchors for other
    /// edge kinds. Prevents backward hairpin U-turns when mindmap or knowledge nodes move.
    #[default]
    AutoByKind,
    /// Resolve both endpoints dynamically with the specified strategy.
    Floating(crate::FloatingStrategy),
    /// Always pin the clicked side (`EdgeAnchor::side(side)`), matching strict flowchart editors.
    PinHandleSide,
}

/// How node perimeter connect handles choose which sides are eligible based on each node's
/// topological role (free whiteboard card vs. mindmap branch node).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum NodeConnectHandleRolePolicy {
    /// Expose `node_connect_handle_sides` on every eligible foreground node.
    #[default]
    AllNodes,
    /// Hybrid whiteboard + mindmap mode: free cards expose all configured sides, while mindmap
    /// branch nodes automatically omit their incoming parent-attachment side and outward
    /// growth/fold side so connect handles never collide with branch trunks or `+/-` adornments.
    AvoidBranchAxes,
    /// Pure mindmap restraint: only free (non-branch) nodes expose perimeter connect handles;
    /// mindmap branch nodes rely on toolbar or `ToolMode::Connect` for cross-links.
    FreeNodesOnly,
}

/// When eligible perimeter connect handles appear around a card.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum NodeConnectHandleVisibility {
    /// Show all eligible sides on the hovered card or single-selected card.
    #[default]
    HoveredOrSelected,
    /// Show all eligible sides on the single-selected card only (zero hover noise while moving
    /// across dense maps).
    SelectedOnly,
    /// Proximity mode: illuminate only the single eligible side nearest to the pointer while
    /// hovering or approaching the hovered/single-selected card.
    NearestSideOnHover,
}

/// Optional keyboard modifier that lets a pointer drag from any node body start an elastic
/// connection wire directly, even when external perimeter connect handles are hidden.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum NodeBodyConnectModifier {
    /// Never hijack normal node body clicks or drags.
    #[default]
    Disabled,
    /// `Alt` / `Option` + drag from a node body starts a wire.
    Alt,
    /// `Alt` + `Shift` + drag from a node body starts a wire without colliding with `Alt`
    /// free-snap/merge or `Shift` multi-select.
    AltShift,
    /// `Ctrl` / `Cmd` (`Secondary`) + drag from a node body starts a wire.
    Secondary,
}

impl NodeBodyConnectModifier {
    #[must_use]
    pub const fn matches(self, modifiers: crate::ModifiersState) -> bool {
        match self {
            Self::Disabled => false,
            Self::Alt => {
                modifiers.alt
                    && !modifiers.shift
                    && !modifiers.control
                    && !modifiers.meta
                    && !modifiers.secondary
            }
            Self::AltShift => {
                modifiers.alt
                    && modifiers.shift
                    && !modifiers.control
                    && !modifiers.meta
                    && !modifiers.secondary
            }
            Self::Secondary => modifiers.only_secondary(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ConnectionPolicy {
    pub acquire_radius_px: f32,
    pub release_radius_px: f32,
    pub default_port_edge_kind: EdgeKind,
    pub default_node_edge_kind: EdgeKind,
    /// Optional default route applied by [`crate::GraphStore::for_profile`] when connecting edges.
    pub default_edge_route: Option<crate::EdgeRoute>,
    /// Optional source marker applied by [`crate::GraphStore::for_profile`] when connecting edges.
    pub default_edge_source_marker: Option<crate::EdgeMarkerKind>,
    /// Optional default target marker applied by [`crate::GraphStore::for_profile`] when connecting edges.
    pub default_edge_target_marker: Option<crate::EdgeMarkerKind>,
    pub port_trigger: ConnectTriggerMode,
    pub node_handle_trigger: ConnectTriggerMode,
    pub node_connect_anchor_mode: NodeConnectAnchorMode,
    pub empty_wire_drop: EmptyWireDropPolicy,
    pub show_node_connect_handles: bool,
    pub node_connect_handle_sides: SideMask,
    pub node_connect_handle_role_policy: NodeConnectHandleRolePolicy,
    pub node_connect_handle_visibility: NodeConnectHandleVisibility,
    pub node_body_connect_modifier: NodeBodyConnectModifier,
    pub node_connect_handle_offset_px: f32,
    pub node_connect_handle_radius_px: f32,
    pub node_connect_handle_hit_radius_px: f32,
    pub small_card_retreat_extent_px: f32,
    pub min_connect_handle_extent_px: f32,
}

impl ConnectionPolicy {
    #[must_use]
    pub const fn with_default_edge_source_marker(mut self, marker: crate::EdgeMarkerKind) -> Self {
        self.default_edge_source_marker = Some(marker);
        self
    }

    #[must_use]
    pub const fn with_node_connect_anchor_mode(mut self, mode: NodeConnectAnchorMode) -> Self {
        self.node_connect_anchor_mode = mode;
        self
    }

    #[must_use]
    pub const fn with_node_connect_handle_role_policy(
        mut self,
        policy: NodeConnectHandleRolePolicy,
    ) -> Self {
        self.node_connect_handle_role_policy = policy;
        self
    }

    #[must_use]
    pub const fn with_node_connect_handle_visibility(
        mut self,
        visibility: NodeConnectHandleVisibility,
    ) -> Self {
        self.node_connect_handle_visibility = visibility;
        self
    }

    #[must_use]
    pub const fn with_node_body_connect_modifier(
        mut self,
        modifier: NodeBodyConnectModifier,
    ) -> Self {
        self.node_body_connect_modifier = modifier;
        self
    }

    #[must_use]
    pub const fn resolve_node_handle_anchor(
        self,
        side: HandlePosition,
        kind: EdgeKind,
    ) -> crate::EdgeAnchor {
        self.node_connect_anchor_mode.resolve(side, kind)
    }
}

impl NodeConnectAnchorMode {
    pub(crate) const fn resolve(self, side: HandlePosition, kind: EdgeKind) -> crate::EdgeAnchor {
        match self {
            NodeConnectAnchorMode::AutoByKind if matches!(kind, EdgeKind::Reference) => {
                crate::EdgeAnchor::Floating(crate::FloatingStrategy::NearestSide)
            }
            NodeConnectAnchorMode::Floating(strategy) => crate::EdgeAnchor::Floating(strategy),
            NodeConnectAnchorMode::AutoByKind | NodeConnectAnchorMode::PinHandleSide => {
                crate::EdgeAnchor::side(side)
            }
        }
    }
}

/// Card sides that expose connection handles. Horizontal means left and right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideMask(u8);

impl SideMask {
    pub const NONE: Self = Self(0);
    pub const HORIZONTAL: Self = Self::NONE
        .with(HandlePosition::Left, true)
        .with(HandlePosition::Right, true);
    pub const VERTICAL: Self = Self::NONE
        .with(HandlePosition::Top, true)
        .with(HandlePosition::Bottom, true);
    pub const ALL: Self = Self(Self::HORIZONTAL.0 | Self::VERTICAL.0);

    #[must_use]
    pub fn from_sides(sides: impl AsRef<[HandlePosition]>) -> Self {
        sides
            .as_ref()
            .iter()
            .fold(Self::NONE, |mask, &side| mask.with(side, true))
    }

    #[must_use]
    pub const fn contains(self, side: HandlePosition) -> bool {
        self.0 & (1 << side as u8) != 0
    }

    #[must_use]
    pub const fn with(self, side: HandlePosition, enabled: bool) -> Self {
        let bit = 1 << side as u8;
        Self(if enabled { self.0 | bit } else { self.0 & !bit })
    }
}

impl Default for ConnectionPolicy {
    fn default() -> Self {
        Self {
            acquire_radius_px: 20.0,
            release_radius_px: 26.0,
            default_port_edge_kind: EdgeKind::Flow,
            default_node_edge_kind: EdgeKind::Reference,
            default_edge_route: None,
            default_edge_source_marker: None,
            default_edge_target_marker: None,
            port_trigger: ConnectTriggerMode::ClickOrDrag,
            node_handle_trigger: ConnectTriggerMode::DragOnly,
            node_connect_anchor_mode: NodeConnectAnchorMode::AutoByKind,
            empty_wire_drop: EmptyWireDropPolicy::EmitWireDrop,
            show_node_connect_handles: false,
            node_connect_handle_sides: SideMask::ALL,
            node_connect_handle_role_policy: NodeConnectHandleRolePolicy::AllNodes,
            node_connect_handle_visibility: NodeConnectHandleVisibility::HoveredOrSelected,
            node_body_connect_modifier: NodeBodyConnectModifier::Disabled,
            node_connect_handle_offset_px: 16.0,
            node_connect_handle_radius_px: 4.0,
            node_connect_handle_hit_radius_px: 8.0,
            small_card_retreat_extent_px: 72.0,
            min_connect_handle_extent_px: 24.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextDragPolicy {
    /// Yield ordinary text presses only on cards already selected at press time.
    SelectWhenSelected,
    #[default]
    SelectText,
    DragCardUnlessEditing,
    SelectWithModifier,
}

/// Default size of a folded container header in canvas units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CollapsedContainerSizing {
    HeaderHeight { height: f32 },
    Fixed { width: f32, height: f32 },
}

impl Default for CollapsedContainerSizing {
    fn default() -> Self {
        Self::HeaderHeight {
            height: Self::FALLBACK,
        }
    }
}

impl CollapsedContainerSizing {
    const FALLBACK: f32 = 44.0;

    pub(crate) fn resolve(self, expanded: CanvasSize) -> CanvasSize {
        let dimension = |value: f32| {
            if value.is_finite() && value > 0.0 {
                value
            } else {
                Self::FALLBACK
            }
        };
        match self {
            Self::HeaderHeight { height } => CanvasSize::new(expanded.width, dimension(height)),
            Self::Fixed { width, height } => CanvasSize::new(dimension(width), dimension(height)),
        }
    }
}

/// Visible resize chrome and the edge targets available between corners.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ResizeHandleStyle {
    EightHandles,
    #[default]
    CornersWithEdgeHit,
    EdgeHitOnly,
}

/// Panel geometry shared by painting, projection and hit testing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MiniMapLayout {
    pub placement: crate::MiniMapPlacement,
    pub insets: ViewInsets,
    pub size: ViewSize,
    pub min_viewport: ViewSize,
    pub inner_padding_px: f32,
}
impl Default for MiniMapLayout {
    fn default() -> Self {
        Self {
            placement: Default::default(),
            insets: ViewInsets::all(8.),
            size: ViewSize::new(196., 126.),
            min_viewport: ViewSize::new(420., 260.),
            inner_padding_px: 8.,
        }
    }
}
impl MiniMapLayout {
    pub fn panel_rect(self, viewport: ViewSize) -> Option<crate::ViewRect> {
        crate::resolve_minimap_panel_rect(
            viewport,
            self.placement,
            self.size,
            self.min_viewport,
            self.insets,
        )
    }
}
// Flatten only the wire representation, keeping legacy fields out of runtime state.
mod minimap_wire {
    use super::*;
    #[derive(Default, Deserialize)]
    struct PartialLayout {
        placement: Option<crate::MiniMapPlacement>,
        insets: Option<ViewInsets>,
        size: Option<ViewSize>,
        min_viewport: Option<ViewSize>,
        inner_padding_px: Option<f32>,
    }
    #[derive(Deserialize)]
    struct LayoutFields {
        minimap: Option<PartialLayout>,
        minimap_size: Option<ViewSize>,
        minimap_min_viewport: Option<ViewSize>,
        minimap_insets: Option<ViewInsets>,
        minimap_margin_px: Option<f32>,
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<MiniMapLayout, D::Error> {
        let old = LayoutFields::deserialize(d)?;
        let nested = old.minimap.unwrap_or_default();
        let defaults = MiniMapLayout::default();
        Ok(MiniMapLayout {
            size: nested.size.or(old.minimap_size).unwrap_or(defaults.size),
            min_viewport: nested
                .min_viewport
                .or(old.minimap_min_viewport)
                .unwrap_or(defaults.min_viewport),
            insets: nested
                .insets
                .or(old.minimap_insets)
                .or_else(|| old.minimap_margin_px.map(ViewInsets::all))
                .unwrap_or(defaults.insets),
            placement: nested.placement.unwrap_or(defaults.placement),
            inner_padding_px: nested.inner_padding_px.unwrap_or(defaults.inner_padding_px),
        })
    }
    pub fn serialize<S: serde::Serializer>(
        layout: &MiniMapLayout,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Nested<'a> {
            minimap: &'a MiniMapLayout,
        }
        Nested { minimap: layout }.serialize(s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(default)]
pub struct SceneSettings {
    pub structural_connectors: crate::StructuralConnectorMode,
    pub collapsed_container_sizing: CollapsedContainerSizing,
    pub compact_zoom: Option<f32>,
    pub overview_zoom: Option<f32>,
    pub compact_min_extent_px: Option<f32>,
    pub overview_min_extent_px: Option<f32>,
    pub zoom_measurement_policy: crate::scene::ZoomMeasurementPolicy,
    pub edge_lod_policy: EdgeLodPolicy,
    /// Half-width of the zoom deadband around each semantic LOD threshold.
    pub lod_hysteresis: f32,
    pub keep_selected_full_lod: bool,
    pub overscan_px: f32,
    pub min_node_hit_size_px: Option<f32>,
    pub min_measured_port_hit_size_px: Option<f32>,
    pub handle_hit_radius_px: f32,
    pub edge_pick_radius_px: f32,
    /// Separation between parallel routes in canvas units.
    pub parallel_edge_spacing: f32,
    #[serde(flatten, with = "minimap_wire")]
    pub minimap: MiniMapLayout,
    #[serde(default)]
    pub summary_bracket_shape: crate::SummaryBracketShape,
    pub include_unmeasured_offscreen: bool,
    pub include_unlabeled_edge_labels: bool,
    pub show_resize_handles: bool,
    #[serde(default)]
    pub resize_handle_style: ResizeHandleStyle,
    #[serde(default = "default_resize_extent")]
    pub min_resize_handle_extent_px: f32,
    pub show_bend_handles: bool,
    pub draggable_edge_labels: bool,
    pub show_reconnect_knobs: bool,
    pub reconnect_knob_min_span_px: f32,
    pub reconnect_knob_inset_px: f32,
    pub side_anchor_fan_out: SideAnchorFanOutPolicy,
    pub edge_crossings: EdgeCrossingPolicy,
    pub offscreen_indicators: OffscreenIndicatorPolicy,
}

const fn default_resize_extent() -> f32 {
    28.0
}

impl Default for SceneSettings {
    fn default() -> Self {
        Self {
            structural_connectors: crate::StructuralConnectorMode::ExplicitEdges,
            collapsed_container_sizing: CollapsedContainerSizing::default(),
            compact_zoom: None,
            overview_zoom: None,
            compact_min_extent_px: None,
            overview_min_extent_px: None,
            zoom_measurement_policy: crate::scene::ZoomMeasurementPolicy::default(),
            edge_lod_policy: EdgeLodPolicy::default(),
            lod_hysteresis: 0.0,
            keep_selected_full_lod: false,
            overscan_px: 128.0,
            min_node_hit_size_px: None,
            min_measured_port_hit_size_px: None,
            handle_hit_radius_px: 9.0,
            edge_pick_radius_px: 12.0,
            parallel_edge_spacing: crate::routing::DEFAULT_PARALLEL_EDGE_SPACING,
            minimap: Default::default(),
            summary_bracket_shape: Default::default(),
            include_unmeasured_offscreen: false,
            include_unlabeled_edge_labels: false,
            show_resize_handles: true,
            resize_handle_style: ResizeHandleStyle::default(),
            min_resize_handle_extent_px: default_resize_extent(),
            show_bend_handles: true,
            draggable_edge_labels: true,
            show_reconnect_knobs: true,
            reconnect_knob_min_span_px: 48.0,
            reconnect_knob_inset_px: 14.0,
            side_anchor_fan_out: SideAnchorFanOutPolicy::Off,
            edge_crossings: EdgeCrossingPolicy::Off,
            offscreen_indicators: OffscreenIndicatorPolicy::Off,
        }
    }
}

impl SceneSettings {
    #[must_use]
    pub const fn with_node_min_extent_px(
        mut self,
        compact: Option<f32>,
        overview: Option<f32>,
    ) -> Self {
        self.compact_min_extent_px = compact;
        self.overview_min_extent_px = overview;
        self
    }

    #[must_use]
    pub fn resolve_lod(&self, zoom: f32) -> crate::NodeLod {
        self.layout_options(ViewSize::default()).resolve_lod(zoom)
    }

    #[must_use]
    pub fn layout_options(self, viewport_size: ViewSize) -> RenderLayoutOptions {
        RenderLayoutOptions {
            viewport_size,
            cull_margin_px: self.overscan_px,
            compact_zoom_threshold: self.compact_zoom,
            overview_zoom_threshold: self.overview_zoom,
            compact_min_extent_px: self.compact_min_extent_px,
            overview_min_extent_px: self.overview_min_extent_px,
            zoom_measurement_policy: self.zoom_measurement_policy,
            edge_lod_policy: self.edge_lod_policy,
            lod_hysteresis: self.lod_hysteresis,
            keep_selected_full_lod: self.keep_selected_full_lod,
            include_unmeasured_offscreen: self.include_unmeasured_offscreen,
            include_unlabeled_edge_labels: self.include_unlabeled_edge_labels,
            show_resize_handles: self.show_resize_handles,
            resize_handle_style: self.resize_handle_style,
            min_resize_handle_extent_px: self.min_resize_handle_extent_px,
            show_bend_handles: self.show_bend_handles,
            show_reconnect_knobs: self.show_reconnect_knobs,
            reconnect_knob_min_span_px: self.reconnect_knob_min_span_px,
            reconnect_knob_inset_px: self.reconnect_knob_inset_px,
            edge_crossings: self.edge_crossings,
            ..RenderLayoutOptions::default()
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum EdgeLodPolicy {
    #[default]
    Full,
    SimplifyBelow {
        simplify_zoom: f32,
        hide_markers_below: f32,
        hide_labels_below: f32,
        fade_non_selected_below: f32,
    },
}

impl EdgeLodPolicy {
    #[must_use]
    pub const fn adaptive() -> Self {
        Self::SimplifyBelow {
            simplify_zoom: 0.35,
            hide_markers_below: 0.45,
            hide_labels_below: 0.55,
            fade_non_selected_below: 0.25,
        }
    }

    pub(crate) fn hides_labels(self, zoom: f32) -> bool {
        matches!(self, Self::SimplifyBelow { hide_labels_below, .. } if zoom < hide_labels_below)
    }
}

/// Placement of a graph clipboard paste.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum PastePlacement {
    StepOffset(crate::CanvasPoint),
    AtPointerOrViewportCenter,
}

impl Default for PastePlacement {
    fn default() -> Self {
        Self::StepOffset(crate::DEFAULT_PASTE_OFFSET)
    }
}

/// Node hit rule for rectangular selection. Lasso selection is independent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum MarqueeSelectionMode {
    #[default]
    Intersects,
    Contains,
    /// Left to right contains, right to left intersects.
    Directional,
}

impl MarqueeSelectionMode {
    pub(crate) fn contains(self, start_x: f32, current_x: f32) -> bool {
        self == Self::Contains || (self == Self::Directional && start_x <= current_x)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct InteractionSettings {
    pub suppress_hover_during_camera_motion: bool,
    pub marquee_selection_mode: MarqueeSelectionMode,
    pub marquee_select_edges: bool,
    pub layout_coordinate_policy: LayoutCoordinatePolicy,
    pub offscreen_indicator_click_policy: OffscreenIndicatorClickPolicy,
    pub paste_placement: PastePlacement,
}

impl Default for InteractionSettings {
    fn default() -> Self {
        Self {
            suppress_hover_during_camera_motion: true,
            marquee_selection_mode: MarqueeSelectionMode::default(),
            marquee_select_edges: true,
            layout_coordinate_policy: LayoutCoordinatePolicy::default(),
            offscreen_indicator_click_policy: OffscreenIndicatorClickPolicy::default(),
            paste_placement: PastePlacement::default(),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LayoutCoordinatePolicy {
    /// Persist gesture coordinates to the document.
    #[default]
    PersistentDocument,
    /// Protect every node's coordinates. Drags require a semantic drop surface.
    ProjectedView,
    /// Protect only projected nodes, leaving freeform siblings editable.
    ProjectedNodesOnly,
}

impl LayoutCoordinatePolicy {
    #[must_use]
    pub const fn is_projected(self) -> bool {
        matches!(self, Self::ProjectedView | Self::ProjectedNodesOnly)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum OffscreenIndicatorClickPolicy {
    Focus,
    EmitEvent,
    #[default]
    FocusAndEmit,
}
/// Synchronous per-pane work limits, independent of persisted scene settings.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameBudgetPolicy {
    /// None solves all visible dirty routes. Zero keeps straight previews until raised.
    pub max_dirty_routes_per_frame: Option<usize>,
    pub crossing_budget: CrossingBudgetPolicy,
}

impl FrameBudgetPolicy {
    /// Solves all visible dirty routes and computes crossings on every frame.
    #[must_use]
    pub const fn unbounded() -> Self {
        Self {
            max_dirty_routes_per_frame: None,
            crossing_budget: CrossingBudgetPolicy::Always,
        }
    }

    /// Solves up to 64 dirty routes per frame and defers crossing gaps while the camera moves.
    #[must_use]
    pub const fn balanced() -> Self {
        Self {
            max_dirty_routes_per_frame: Some(64),
            crossing_budget: CrossingBudgetPolicy::DeferDuringCameraMotion,
        }
    }

    /// Solves up to 16 dirty routes per frame and computes crossings only at zoom `>= 0.65`.
    #[must_use]
    pub const fn strict() -> Self {
        Self {
            max_dirty_routes_per_frame: Some(16),
            crossing_budget: CrossingBudgetPolicy::MinZoom(0.65),
        }
    }
}

/// When to compute fine crossing gaps for the current frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum CrossingBudgetPolicy {
    #[default]
    Always,
    DeferDuringCameraMotion,
    MinZoom(f32),
}

/// The complete input, camera, interaction, and scene policy for one canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CanvasProfile {
    pub bindings: InputBindings,
    pub gestures: GestureSettings,
    pub camera: CameraSettings,
    pub connection: ConnectionPolicy,
    pub drop: DropPolicy,
    pub text: TextDragPolicy,
    pub interaction: InteractionSettings,
    pub scene: SceneSettings,
    pub frame_budget: FrameBudgetPolicy,
    pub motion: MotionProfile,
}

impl Default for CanvasProfile {
    fn default() -> Self {
        Self::spatial_hypertext()
    }
}

impl CanvasProfile {
    /// Increase hit targets and motion tolerances for finger input on a logical-pixel canvas.
    #[must_use]
    pub fn with_touch_defaults(mut self) -> Self {
        self.connection.node_connect_handle_visibility =
            NodeConnectHandleVisibility::HoveredOrSelected;
        self.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag;
        // Only node handles emit quick-create events. Ports arm a tap-to-connect gesture.
        self.connection.port_trigger = ConnectTriggerMode::ClickOrDrag;
        self.connection.node_connect_handle_hit_radius_px = 22.0;
        self.scene.min_node_hit_size_px = Some(44.0);
        self.scene.min_measured_port_hit_size_px = Some(44.0);
        self.scene.handle_hit_radius_px = 22.0;
        self.scene.edge_pick_radius_px = 16.0;
        self.gestures.node_drag_threshold_px = 10.0;
        self.gestures.connection_drag_threshold_px = 10.0;
        self.gestures.canvas_drag_threshold_px = 10.0;
        self.gestures.double_click_slop_px = 16.0;
        self
    }

    /// Free placement with persistent document coordinates and device-aware scrolling.
    #[must_use]
    pub fn spatial_hypertext() -> Self {
        Self {
            bindings: InputBindings::for_preset(InputPreset::Auto),
            gestures: GestureSettings::default(),
            camera: CameraSettings::default(),
            connection: ConnectionPolicy {
                show_node_connect_handles: true,
                node_connect_handle_visibility: NodeConnectHandleVisibility::NearestSideOnHover,
                empty_wire_drop: EmptyWireDropPolicy::Cancel,
                ..ConnectionPolicy::default()
            },
            drop: DropPolicy {
                orientation: crate::BranchLayoutMode::Bilateral,
                merge_mode: DropMergeMode::Disabled,
                child_zone: ChildDropZoneMode::ExternalSideBadge {
                    width_px: 88.0,
                    height_px: 32.0,
                    gap_px: 10.0,
                },
                enable_sibling_reorder: false,
                single_node_reparent_only: true,
                single_node_merge_only: true,
                ..DropPolicy::default()
            },
            text: TextDragPolicy::DragCardUnlessEditing,
            interaction: InteractionSettings::default(),
            scene: SceneSettings::default(),
            frame_budget: FrameBudgetPolicy::default(),
            motion: MotionProfile::snappy(),
        }
    }

    #[must_use]
    pub fn mindmap_derived() -> Self {
        Self::mindmap().with_derived_structural_connectors(crate::EdgeRoute::mindmap_branch())
    }

    /// A pane-local mind map with derived branches and click-or-drag node handles.
    /// Solve up to 64 dirty routes per frame and defer crossings while the camera moves.
    #[must_use]
    pub fn projected_mindmap() -> Self {
        let mut profile = Self::mindmap_derived();
        profile.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
        profile.scene.resize_handle_style = ResizeHandleStyle::CornersWithEdgeHit;
        profile.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag;
        profile.frame_budget = FrameBudgetPolicy::balanced();
        profile
    }

    /// An indented, pane-local outline with invisible resize bands along row edges.
    #[must_use]
    pub fn projected_outline() -> Self {
        let mut profile = Self::projected_mindmap();
        profile.drop.orientation = crate::BranchLayoutMode::IndentOutline;
        profile.scene.resize_handle_style = ResizeHandleStyle::EdgeHitOnly;
        profile
    }

    #[must_use]
    pub fn with_derived_structural_connectors(mut self, route: crate::EdgeRoute) -> Self {
        self.scene.structural_connectors = crate::StructuralConnectorMode::derived(route);
        self
    }

    /// Bilateral branches with persistent coordinates, subtree dragging and sibling reordering.
    #[must_use]
    pub fn mindmap() -> Self {
        let mut profile = Self::spatial_hypertext();
        profile.motion = MotionProfile::fluid();
        profile.gestures.carry_branch_subtree = true;
        profile.gestures.alt_disables_drag_carry = false;
        profile.gestures.structural_edge_delete_detaches_branch = true;
        profile.connection.node_connect_handle_role_policy =
            NodeConnectHandleRolePolicy::AvoidBranchAxes;
        profile.connection.node_connect_handle_visibility =
            NodeConnectHandleVisibility::NearestSideOnHover;
        profile.drop.emit_blank_canvas_drop_request = true;
        profile.drop.child_zone = ChildDropZoneMode::BodyEdgeRatio(0.36);
        profile.drop.enable_sibling_reorder = true;
        profile.scene.compact_zoom = Some(0.50);
        profile.scene.overview_zoom = Some(0.28);
        profile
    }

    #[must_use]
    pub fn workflow() -> Self {
        let mut profile = Self::spatial_hypertext();
        profile.bindings.arrow_key_mode = crate::ArrowKeyMode::SpatialOnly;
        profile.bindings.branch_shortcuts = false;
        profile.drop.child_zone = ChildDropZoneMode::Disabled;
        profile.drop.edge_drop_mode = crate::EdgeDropMode::Splice;
        profile.drop.edge_splice_radius_px = 22.0;
        profile.connection = ConnectionPolicy::default();
        profile.text = TextDragPolicy::SelectText;
        profile
    }

    #[must_use]
    pub fn shader_graph() -> Self {
        let mut profile = Self::workflow();
        profile.bindings = InputBindings::for_preset(InputPreset::Blueprint);
        profile.drop.edge_splice_radius_px = 26.0;
        profile.connection.acquire_radius_px = 18.0;
        profile.connection.port_trigger = ConnectTriggerMode::DragOnly;
        profile.connection.default_edge_route = Some(crate::EdgeRoute::shader_noodle());
        profile.connection.default_edge_target_marker = Some(crate::EdgeMarkerKind::None);
        profile.scene.edge_pick_radius_px = 14.0;
        profile.scene.min_node_hit_size_px = Some(30.0);
        profile
    }

    /// Selects the fluid preset for the camera and all other motion channels.
    #[must_use]
    pub fn with_fluid_camera(self) -> Self {
        self.with_motion_preset(MotionPreset::Fluid)
    }

    #[must_use]
    pub fn with_motion(mut self, motion: MotionProfile) -> Self {
        self.motion = motion;
        self
    }

    #[must_use]
    pub fn with_motion_preset(self, preset: MotionPreset) -> Self {
        self.with_motion(MotionProfile::for_preset(preset))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum SideAnchorFanOutPolicy {
    #[default]
    Off,
    SpreadPeers {
        corner_inset: f32,
        preferred_spacing: f32,
        /// Maximum fraction of a side occupied by the entire group of peers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_span_ratio: Option<f32>,
    },
}
impl SideAnchorFanOutPolicy {
    #[must_use]
    pub const fn balanced() -> Self {
        Self::SpreadPeers {
            corner_inset: 0.14,
            preferred_spacing: 18.0,
            max_span_ratio: None,
        }
    }

    /// Caps the total spread. Ratios outside (0, 1] are ignored.
    #[must_use]
    pub const fn with_max_span_ratio(mut self, ratio: f32) -> Self {
        if let Self::SpreadPeers { max_span_ratio, .. } = &mut self {
            *max_span_ratio = Some(ratio);
        }
        self
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum EdgeCrossingPolicy {
    #[default]
    #[serde(alias = "none")]
    Off,
    /// A raised arc across the intersection in vector exports.
    Bridge {
        width_px: f32,
        max_crossings: usize,
    },
    /// A soft knockout behind the crossing in vector exports.
    Halo {
        width_px: f32,
        max_crossings: usize,
    },
    Gap {
        width_px: f32,
        max_crossings: usize,
    },
}
impl EdgeCrossingPolicy {
    /// Explicitly disable crossings. Preserves the legacy serialized spelling.
    #[allow(non_upper_case_globals)]
    pub const None: Self = Self::Off;
    pub(crate) fn limits(self) -> Option<(f32, usize)> {
        match self {
            Self::Off => None,
            Self::Gap {
                width_px,
                max_crossings,
            }
            | Self::Bridge {
                width_px,
                max_crossings,
            }
            | Self::Halo {
                width_px,
                max_crossings,
            } => Some((width_px, max_crossings)),
        }
    }
    #[must_use]
    pub const fn subtle() -> Self {
        Self::Gap {
            width_px: 10.0,
            max_crossings: 256,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum OffscreenIndicatorPolicy {
    #[default]
    Off,
    Active {
        max_indicators: usize,
        cluster_distance_px: f32,
        selected_only: bool,
        #[serde(default)]
        include_containers: bool,
    },
}
impl OffscreenIndicatorPolicy {
    #[must_use]
    pub const fn standard() -> Self {
        Self::Active {
            max_indicators: 8,
            cluster_distance_px: 48.0,
            selected_only: false,
            include_containers: false,
        }
    }

    #[must_use]
    pub const fn selected_only() -> Self {
        Self::Active {
            max_indicators: 8,
            cluster_distance_px: 48.0,
            selected_only: true,
            include_containers: false,
        }
    }
}
