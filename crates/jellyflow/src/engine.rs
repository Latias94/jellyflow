//! Canvas interaction, scene, camera, and command orchestration.

mod camera;
pub use camera::FitGeometry;
mod clicks;
mod commands;
mod dispatch;
mod frame;
mod overrides;
mod pointer;
mod visual;

use rustc_hash::FxHashMap;

use crate::interaction::CanvasController;
use crate::view::LiveGeometry;
use crate::{
    CanvasEffects, CanvasPoint, CanvasProfile, CanvasSize, CanvasView, DocumentStamp, EmphasisMode,
    GraphCommandTarget, GraphId, GraphPolicy, GraphRevisions, GraphSource, HitPlan,
    InteractionPresentation, LayoutAnimator, LayoutSnapshot, MiniMapProjection, NodeId, NodeLod,
    PointerButton, PointerSample, PortId, SceneSettings, Selection, SelectionMode, ToolMode,
    ViewRect, ViewSize, ViewState, ViewportAnimator, ViewportHistory,
};

use self::clicks::ClickTracker;
use self::frame::OverlayRegistration;

/// The snapshot identifies a different graph from the supplied source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("expected view state for graph {expected}, got {actual}")]
#[non_exhaustive]
pub struct ViewStateMismatch {
    pub expected: GraphId,
    pub actual: GraphId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CameraGestureOwner {
    Canvas,
    Blocked,
}

#[derive(Debug, Clone, Copy)]
enum HeldPointer {
    Gesture(PointerButton),
    CustomPrimary {
        doc: crate::DocumentKey,
        last_view: crate::ViewPoint,
        last_canvas: CanvasPoint,
        pressure: Option<f32>,
        modifiers: crate::ModifiersState,
    },
    Adornment {
        node: NodeId,
        slot: u32,
        fallback: Option<PointerFallback>,
    },
    RightClickOrPan {
        start: PointerSample,
        part: crate::CanvasPart,
        fallback: Option<PointerFallback>,
    },
    Click {
        part: crate::CanvasPart,
        start: crate::ViewPoint,
        mode: SelectionMode,
        fallback: Option<PointerFallback>,
    },
    Branch {
        child: NodeId,
        start: crate::ViewPoint,
        can_reparent: bool,
        dragged: bool,
        mode: SelectionMode,
    },
    MiniMap(MiniMapProjection),
}

impl HeldPointer {
    fn button(self) -> PointerButton {
        match self {
            Self::Gesture(button) => button,
            Self::RightClickOrPan { .. } => PointerButton::Right,
            Self::Adornment { .. }
            | Self::CustomPrimary { .. }
            | Self::Branch { .. }
            | Self::Click { .. }
            | Self::MiniMap(_) => PointerButton::Left,
        }
    }

    fn clear_fallback(&mut self) {
        match self {
            Self::Adornment { fallback, .. }
            | Self::RightClickOrPan { fallback, .. }
            | Self::Click { fallback, .. } => {
                *fallback = None;
            }
            _ => {}
        }
    }
}

impl DocumentStamp {
    fn spatial_key(self) -> (crate::DocumentKey, Option<(u64, u64)>) {
        (
            self.key,
            self.known_revisions().map(|rev| rev.spatial_key()),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EditState {
    node: NodeId,
    focus_root: Option<NodeId>,
    collapsed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PointerFallback {
    rect: ViewRect,
    stamp: FrameHitStamp,
    occluder_rev: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct FrameHitStamp {
    pane: PaneId,
    document: Option<crate::DocumentKey>,
    revisions: Option<GraphRevisions>,
    scene: u64,
    layout_generation: u64,
    viewport: crate::ViewportTransform,
    size: ViewSize,
    safe_insets: crate::ViewInsets,
    editing_node: Option<NodeId>,
    presentation_active: bool,
}

#[derive(Debug, Clone, Copy)]
struct TextSurface {
    hit: crate::HitTarget,
    modifiers: crate::ModifiersState,
    context: crate::InputContext,
    container_interior: bool,
    scene: u64,
    viewport: crate::ViewportTransform,
}

/// Runtime identity of a pane. Cloning an engine starts a distinct pane epoch.
#[derive(Debug, Copy, Clone, Default, Eq, PartialEq, Hash)]
pub struct PaneId(u64);
impl PaneId {
    /// Opaque process-local value for comparing captured pane identities.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }

    fn mint() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            if id != 0 {
                return Self(id);
            }
        }
    }
}
#[derive(Debug, Copy, Clone, Default, Eq, PartialEq)]
pub(crate) struct MountToken {
    pane: PaneId,
    seq: u64,
}
#[derive(Debug)]
pub(crate) struct PendingFrame(Option<MountToken>, MountToken);
impl Default for PendingFrame {
    fn default() -> Self {
        Self(
            None,
            MountToken {
                pane: PaneId::mint(),
                seq: 0,
            },
        )
    }
}
impl CanvasView {
    /// Runtime identity shared with the owning engine. Clones start a distinct pane.
    #[must_use]
    pub fn pane_id(&self) -> PaneId {
        self.pending_frame.1.pane
    }
}

impl PendingFrame {
    fn begin(&mut self) -> MountToken {
        if self.1.seq == u64::MAX {
            *self = Self::default()
        }
        self.1.seq += 1;
        self.0 = Some(self.1);
        self.1
    }
}
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum FinishFrameStatus {
    Accepted,
    Superseded,
    StaleSource,
    InvalidatedDuringSync,
    BuffersBusy,
}
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum PublishHitsOutcome {
    Published,
    RejectedStaleFrame,
    RejectedSuperseded,
    BuffersBusy,
}
#[derive(Debug, Clone)]
struct GestureSnapshot {
    stamp: (u64, u64, u64),
    geometry: std::sync::Arc<LiveGeometry>,
}
#[derive(Debug, Clone, Default)]
struct FrameBuffers {
    gesture: Option<GestureSnapshot>,
    input_plan: Option<HitPlan>,
    input_geometry: Option<Box<crate::scene::InputGeometryScratch>>,
    brackets: Option<Box<crate::EdgePaintPlan>>,
    chrome: crate::scene::ChromeScratch,
    geometry: Vec<std::sync::Arc<crate::scene::HitGeometry>>,
    native: Vec<std::sync::Arc<crate::FrameHits>>,
    empty: std::sync::Arc<crate::FrameHits>,
    geometry_reuse_hits: u64,
    geometry_pool_misses: u64,
    retained_snapshot_fallbacks: u64,
    native_hits_pool_misses: u64,
    arena_growths: u64,
}

impl Clone for PendingFrame {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Optional presentation layers selected by a host renderer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DebugOverlayLayers {
    pub stats_hud: bool,
    pub spatial_bounds: bool,
    pub hit_rects: bool,
    pub label_obstacles: bool,
    pub port_anchors: bool,
    pub lod_badges: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DebugOverlayOptions {
    #[default]
    Off,
    Active(DebugOverlayLayers),
}
impl DebugOverlayOptions {
    #[must_use]
    pub fn hud() -> Self {
        Self::Active(DebugOverlayLayers {
            stats_hud: true,
            ..Default::default()
        })
    }
    #[must_use]
    pub const fn all() -> Self {
        Self::Active(DebugOverlayLayers {
            stats_hud: true,
            spatial_bounds: true,
            hit_rects: true,
            label_obstacles: true,
            port_anchors: true,
            lod_badges: true,
        })
    }
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Active(_))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct NeedsTickBreakdown {
    /// Visible routes still using temporary endpoint segments.
    pub deferred_routes: bool,
    /// Deferred routes can consume work on the next frame.
    pub route_progress: bool,
    pub animated_edges: bool,
    pub viewport_animation: bool,
    pub layout_animation: bool,
    pub preview_animation: bool,
    pub drag_auto_pan: bool,
    pub optical_animation: bool,
    pub exit_ghost_animation: bool,
}
impl NeedsTickBreakdown {
    #[must_use]
    pub const fn needs_visual_frame(self) -> bool {
        self.needs_tick()
            || self.route_progress
            || self.animated_edges
            || self.optical_animation
            || self.exit_ghost_animation
    }

    #[must_use]
    pub const fn needs_tick(self) -> bool {
        self.viewport_animation
            || self.layout_animation
            || self.preview_animation
            || self.drag_auto_pan
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub struct CanvasWake {
    pub redraw: bool,
    pub motion: NeedsTickBreakdown,
    pub settle: Option<crate::ViewportSettleWake>,
}
impl CanvasWake {
    pub const fn is_idle(self) -> bool {
        !self.redraw && !self.needs_visual_frame() && self.settle.is_none()
    }
    pub const fn needs_visual_frame(self) -> bool {
        self.motion.needs_visual_frame()
    }
    pub const fn needs_tick(self) -> bool {
        self.motion.needs_tick()
    }
    pub fn timer_transition(
        self,
        previous: Option<crate::ViewportSettleWake>,
    ) -> ViewportTimerAction {
        if self.settle == previous {
            ViewportTimerAction::NoChange
        } else {
            self.settle
                .map_or(ViewportTimerAction::Cancel, ViewportTimerAction::Schedule)
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ViewportTimerAction {
    #[default]
    NoChange,
    Cancel,
    Schedule(crate::ViewportSettleWake),
}
/// Cumulative host protocol warnings for one pane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameProtocolCounters {
    pub unpublished_hit_frames: u64,
    pub missed_drop_label_publishes: u64,
    pub stale_mounts_discarded: u64,
}

/// Publication obligations and warnings at the time of inspection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameProtocolStatus {
    pub counters: FrameProtocolCounters,
    pub awaiting_hit_publish: bool,
    pub awaiting_drop_label_publish: bool,
}

/// On-demand snapshot. Frame counts refer to the last completed frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CanvasDiagnostics {
    pub frame_protocol: FrameProtocolCounters,
    pub geometry_reuse_hits: u64,
    pub geometry_pool_misses: u64,
    pub retained_snapshot_fallbacks: u64,
    pub native_hits_pool_misses: u64,
    pub arena_growths: u64,
    pub revisions: crate::ViewRevisions,
    pub scene_rev: u64,
    pub last_sync_kind: crate::SyncKind,
    pub last_frame: Option<crate::FrameStats>,
    pub needs_tick: NeedsTickBreakdown,
    pub total_nodes: usize,
    pub total_edges: usize,
    pub selected_nodes: usize,
    pub selected_edges: usize,
    pub measured_nodes: usize,
    pub measured_ports: usize,
    pub cached_routes: usize,
    pub dirty_edges: usize,
    pub parallel_ranks: usize,
    pub content_bounds_cached: bool,
    pub node_index_entries: usize,
    pub edge_index_entries: usize,
    pub spatial_cells: usize,
    pub spatial_levels: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MiniMapKey {
    pub document: crate::DocumentKey,
    pub geometry: u64,
    pub selection: u64,
    pub chrome: u64,
    pub show_edges: bool,
    pub max_edges: Option<usize>,
    pub safe_insets: crate::ViewInsets,
    pub reconnecting: Option<crate::EdgeId>,
    pub detached_branch: Option<NodeId>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct MiniMapWorld {
    pub cards: Vec<(NodeId, crate::CanvasRect, bool, bool, crate::NodeEmphasis)>,
    pub edges: Vec<(CanvasPoint, CanvasPoint)>,
}

#[derive(Debug, Clone)]
pub(crate) struct MiniMapCache {
    pub key: MiniMapKey,
    pub motion: crate::view::LiveNodeRects,
    pub world: MiniMapWorld,
    pub projection: MiniMapProjection,
    pub scene: crate::MiniMapScene,
}

#[derive(Debug, Clone, Copy)]
struct MidGesturePan {
    last_view: Option<crate::ViewPoint>,
    moved: bool,
}

/// A renderer-neutral canvas. Adapters supply native samples and measurements, then carry out
/// returned effects; only this engine decides gesture ownership and when to submit a command.
#[derive(Debug, Clone)]
pub struct CanvasEngine {
    protocol: FrameProtocolCounters,
    awaiting_hit_publish: bool,
    deferred_routes: bool,
    deferred_notice: bool,
    buffers: FrameBuffers,
    dirty_redraw: u64,
    presented_redraw: u64,
    animated_edges_visible: bool,
    view: CanvasView,
    controller: CanvasController,
    document: Option<crate::DocumentKey>,
    spatial_stamp: Option<(crate::DocumentKey, Option<(u64, u64)>)>,
    synced_revisions: Option<GraphRevisions>,
    drop_probe_dirty: bool,
    awaiting_drop_label_publish: bool,
    probed_labels: u64,
    over_overlay: bool,
    over_occluder: bool,
    graph_policy: Option<GraphPolicy>,
    gesture_stamp: Option<DocumentStamp>,
    pointer: Option<HeldPointer>,
    // Retain the legacy input panel for stationary modifier updates and auto-pan ticks.
    last_sample: Option<(PointerSample, Option<ViewRect>)>,
    release_pending: bool,
    pending_events: Vec<crate::CanvasEvent>,
    keymap: crate::KeymapOverrides,
    mid_gesture_pan: Option<MidGesturePan>,
    pending_gesture_camera_sync: bool,
    pending_hover_refresh: bool,
    last_input_allows_body_connect: bool,
    hover_suppressed_by_camera: bool,
    body_connect_hover: bool,
    zoom_detent_accum: f64,
    overscroll_return: bool,
    space_held: bool,
    space_pan_key: Option<crate::LogicalKey>,
    external_text_editing: bool,
    observed_editor: Option<NodeId>,
    edit_generation: u64,
    edit: Option<EditState>,
    clicks: ClickTracker,
    animator: ViewportAnimator,
    viewport_settle: crate::ViewportSettleTracker,
    settle_generation: u64,
    reported_timer: Option<crate::ViewportSettleWake>,
    pending_settled: Option<crate::ViewportSettled>,
    system_reduce_motion: bool,
    host_reduce_motion: bool,
    optical: visual::OpticalTracker,
    exiting: visual::ExitingScene,
    motion_origin: crate::ChangeOrigin,
    viewport_history: ViewportHistory,
    camera_preview_start: Option<crate::ViewportTransform>,
    peek_restore: Option<crate::RevealRestore>,
    layout_generation: u64,
    layout_animator: LayoutAnimator,
    preview_animator: LayoutAnimator,
    preview_slot: Option<crate::DropPreview>,
    viewport_size: ViewSize,
    frame_rev: u64,
    presentation_rev: u64,
    last_stats: Option<crate::FrameStats>,
    observed_selection: Selection,
    observed_viewport: crate::ViewportTransform,
    observed_revisions: crate::ViewRevisions,
    native_indicators: bool,
    hide_drop_badges: bool,
    hit_plan: Option<HitPlan>,
    overlays: Vec<OverlayRegistration>,
    // While chrome is being rebuilt, move the native data here to preserve valid measurements.
    saved_hits: std::sync::Arc<crate::FrameHits>,
    hit_stamp: Option<FrameHitStamp>,
    last_frame_rev: Option<u64>,
    text_surface: Option<TextSurface>,
    last_lod: Option<NodeLod>,
    camera_owners: FxHashMap<Option<crate::WheelSource>, CameraGestureOwner>,
    occluder_rev: u64,
    occluders: std::sync::Arc<[ViewRect]>,
    minimap_override: Option<Option<ViewRect>>,
    minimap_padding_px: Option<f32>,
    pub(crate) minimap_cache: Option<Box<MiniMapCache>>,
    keyboard_focus_visible: bool,
    keyboard_reveal: Option<(NodeId, crate::ViewportTransform)>,
}

impl Default for CanvasEngine {
    fn default() -> Self {
        Self::new(CanvasProfile::default())
    }
}

impl CanvasEngine {
    #[must_use]
    pub fn new(mut profile: CanvasProfile) -> Self {
        let mut view = CanvasView::new();
        profile.scene.structural_connectors =
            view.validated_connectors(profile.scene.structural_connectors);
        view.detach_structural_edges = profile.gestures.structural_edge_delete_detaches_branch;
        view.configure_connectors(
            profile.scene.structural_connectors,
            profile.drop.orientation,
        );
        view.viewport = profile
            .camera
            .constrain(view.viewport)
            .unwrap_or(view.viewport);
        view.summary_bracket_shape = profile.scene.summary_bracket_shape;
        view.set_parallel_edge_spacing(profile.scene.parallel_edge_spacing);
        view.set_side_anchor_fan_out(profile.scene.side_anchor_fan_out);
        view.set_min_node_hit_size(profile.scene.min_node_hit_size_px);
        view.set_min_measured_port_hit_size(profile.scene.min_measured_port_hit_size_px);
        view.set_collapsed_container_sizing(profile.scene.collapsed_container_sizing);
        let _ = view.sync_view_interaction_policy(&profile);
        let mut viewport_settle = crate::ViewportSettleTracker::default();
        viewport_settle.reset(view.viewport(), ViewSize::default());
        let mut engine = Self {
            protocol: Default::default(),
            awaiting_hit_publish: false,
            deferred_routes: false,
            deferred_notice: false,
            buffers: Default::default(),
            dirty_redraw: 1,
            presented_redraw: 0,
            animated_edges_visible: false,
            view,
            controller: CanvasController::new(profile),
            document: None,
            spatial_stamp: None,
            synced_revisions: None,
            drop_probe_dirty: false,
            awaiting_drop_label_publish: false,
            probed_labels: 0,
            over_overlay: false,
            over_occluder: false,
            graph_policy: None,
            gesture_stamp: None,
            pointer: None,
            last_sample: None,
            release_pending: false,
            pending_events: Vec::new(),
            keymap: crate::KeymapOverrides::default(),
            mid_gesture_pan: None,
            pending_gesture_camera_sync: false,
            pending_hover_refresh: false,
            last_input_allows_body_connect: false,
            hover_suppressed_by_camera: false,
            body_connect_hover: false,
            zoom_detent_accum: 0.,
            overscroll_return: false,
            space_held: false,
            space_pan_key: None,
            external_text_editing: false,
            observed_editor: None,
            edit_generation: 0,
            edit: None,
            clicks: ClickTracker::default(),
            animator: ViewportAnimator::default(),
            viewport_settle,
            settle_generation: 0,
            reported_timer: None,
            pending_settled: None,
            system_reduce_motion: false,
            host_reduce_motion: false,
            optical: Default::default(),
            exiting: Default::default(),
            motion_origin: crate::ChangeOrigin::Programmatic,
            viewport_history: ViewportHistory::default(),
            camera_preview_start: None,
            peek_restore: None,
            layout_generation: 0,
            layout_animator: LayoutAnimator::default(),
            preview_animator: LayoutAnimator::default(),
            preview_slot: None,
            viewport_size: ViewSize::default(),
            frame_rev: 0,
            presentation_rev: 0,
            last_stats: None,
            observed_selection: Default::default(),
            observed_viewport: Default::default(),
            observed_revisions: Default::default(),
            native_indicators: false,
            hide_drop_badges: false,
            hit_plan: None,
            overlays: Vec::new(),
            saved_hits: Default::default(),
            hit_stamp: None,
            last_frame_rev: None,
            text_surface: None,
            last_lod: None,
            camera_owners: FxHashMap::default(),
            occluder_rev: 0,
            occluders: Default::default(),
            minimap_override: None,
            minimap_padding_px: None,
            minimap_cache: None,
            keyboard_focus_visible: false,
            keyboard_reveal: None,
        };
        engine.configure_motion();
        engine
    }

    #[must_use]
    pub const fn view(&self) -> &CanvasView {
        &self.view
    }

    #[must_use]
    pub const fn default_node_size(&self) -> CanvasSize {
        self.view.default_node_size()
    }

    pub fn set_default_node_size<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        size: CanvasSize,
    ) -> bool {
        let before = self.view.scene_rev();
        if !self.view.set_default_node_size(size) {
            return false;
        }
        self.measurements_invalidated(before);
        self.sync(source);
        true
    }

    #[must_use]
    pub const fn profile(&self) -> &CanvasProfile {
        &self.controller.profile
    }

    /// Updates scene and hit settings while keeping the active gesture and animation.
    pub fn set_scene_settings(&mut self, mut scene: SceneSettings) {
        scene.structural_connectors = self.view.validated_connectors(scene.structural_connectors);
        if self.controller.profile.scene != scene {
            self.view.summary_bracket_shape = scene.summary_bracket_shape;
            self.controller.profile.scene = scene;
            self.view.advance_scene_rev();
            self.view.clear_drop_labels();
            self.hit_stamp = None;
            self.view.set_min_node_hit_size(scene.min_node_hit_size_px);
            self.view.configure_connectors(
                scene.structural_connectors,
                self.controller.profile.drop.orientation,
            );
            self.view
                .set_parallel_edge_spacing(scene.parallel_edge_spacing);
            self.view.set_side_anchor_fan_out(scene.side_anchor_fan_out);
            self.view
                .set_min_measured_port_hit_size(scene.min_measured_port_hit_size_px);
            self.view
                .set_collapsed_container_sizing(scene.collapsed_container_sizing);
            self.invalidate_frame();
        }
    }

    /// Switches the active branch layout orientation (`Bilateral`, `Right`, `TopDown`,
    /// `IndentOutline`, `Radial`, etc.) and updates derived structural connectors in place without
    /// cancelling active animations.
    pub fn set_branch_layout_mode(&mut self, orientation: crate::BranchLayoutMode) {
        if self.controller.profile.drop.orientation != orientation {
            self.controller.profile.drop.orientation = orientation;
            let _ = self
                .view
                .sync_view_interaction_policy(&self.controller.profile);
            self.view.clear_drop_labels();
            self.drop_probe_dirty = true;
            self.hit_stamp = None;
            self.view
                .configure_connectors(self.view.structural_connectors(), orientation);
            self.invalidate_frame();
        }
    }

    pub fn set_zoom_range(&mut self, value: crate::ZoomRange) -> bool {
        if self.profile().camera.zoom_range == value {
            return false;
        }
        self.controller.profile.camera.zoom_range = value;
        self.reconstrain_camera();
        true
    }

    pub fn set_camera_constraints(&mut self, value: crate::ViewportConstraints) -> bool {
        if self.profile().camera.constraints == value {
            return false;
        }
        self.controller.profile.camera.constraints = value;
        self.reconstrain_camera();
        true
    }

    pub fn set_arrow_key_mode(&mut self, value: crate::ArrowKeyMode) -> bool {
        let mut bindings = self.profile().bindings;
        bindings.arrow_key_mode = value;
        self.set_input_bindings(bindings)
    }

    pub fn set_tab_navigation_policy(&mut self, value: crate::TabNavigationPolicy) -> bool {
        let mut bindings = self.profile().bindings;
        bindings.tab_navigation = value;
        self.set_input_bindings(bindings)
    }

    /// Replace pane-local drop surfaces. Pass an empty slice to clear them.
    pub fn set_custom_drop_regions(&mut self, regions: &[crate::CustomDropRegion]) -> bool {
        if self.view.custom_drop_regions == regions {
            return false;
        }
        let allowed = self.view.allows_internal_drop();
        self.view.has_valid_custom_drop_regions =
            regions.iter().any(|r| r.rect.is_positive_finite());
        self.view.custom_drop_regions.clear();
        self.view.custom_drop_regions.extend_from_slice(regions);
        if self.view.is_projected_view() && allowed != self.view.allows_internal_drop() {
            self.cancel_disabled_projected_drag();
            self.view.advance_scene_rev();
            self.hit_stamp = None;
        }
        self.drop_probe_dirty = true;
        self.invalidate_frame();
        true
    }

    fn cancel_disabled_projected_drag(&mut self) {
        if self.view.is_projected_view()
            && !self.view.allows_internal_drop()
            && (matches!(
                self.pointer,
                Some(HeldPointer::Branch {
                    child,
                    can_reparent: true,
                    ..
                }) if self.view.locks_node_coordinates(child)
            ) || self.controller.dragging_locked_nodes(&self.view))
        {
            self.cancel_gesture();
        }
    }

    /// Change synchronous work limits without resetting camera or input state.
    pub fn set_frame_budget_policy(&mut self, policy: crate::FrameBudgetPolicy) -> bool {
        if self.profile().frame_budget == policy {
            return false;
        }
        self.controller.profile.frame_budget = policy;
        self.invalidate_frame();
        true
    }

    pub fn set_edge_crossing_policy(&mut self, value: crate::EdgeCrossingPolicy) -> bool {
        let mut scene = self.profile().scene;
        if scene.edge_crossings == value {
            return false;
        }
        scene.edge_crossings = value;
        self.set_scene_settings(scene);
        true
    }

    pub fn set_side_anchor_fan_out(&mut self, value: crate::SideAnchorFanOutPolicy) -> bool {
        let mut scene = self.profile().scene;
        if scene.side_anchor_fan_out == value {
            return false;
        }
        scene.side_anchor_fan_out = value;
        self.set_scene_settings(scene);
        true
    }

    pub fn set_offscreen_indicator_policy(
        &mut self,
        value: crate::OffscreenIndicatorPolicy,
    ) -> bool {
        let mut scene = self.profile().scene;
        if scene.offscreen_indicators == value {
            return false;
        }
        scene.offscreen_indicators = value;
        self.set_scene_settings(scene);
        true
    }

    pub fn set_edge_lod_policy(&mut self, value: crate::EdgeLodPolicy) -> bool {
        let mut scene = self.profile().scene;
        if scene.edge_lod_policy == value {
            return false;
        }
        scene.edge_lod_policy = value;
        self.set_scene_settings(scene);
        true
    }

    /// Suppress idle hover during camera motion without interrupting wire snapping.
    pub fn set_suppress_hover_during_camera_motion(&mut self, suppress: bool) -> bool {
        if self
            .controller
            .profile
            .interaction
            .suppress_hover_during_camera_motion
            == suppress
        {
            return false;
        }
        self.controller
            .profile
            .interaction
            .suppress_hover_during_camera_motion = suppress;
        if !suppress {
            self.resume_camera_hover();
        } else if (self.is_camera_active() || self.has_canvas_owned_camera_stream())
            && self.controller.is_idle()
        {
            self.hover_suppressed_by_camera = true;
            self.pending_hover_refresh = false;
            self.controller.clear_hover();
            self.refresh_optical();
        }
        self.invalidate_frame();
        true
    }

    /// Change the wheel and pinch zoom stop, discarding any accumulated breakout travel.
    pub fn set_zoom_detent(&mut self, detent: Option<crate::ZoomDetent>) -> bool {
        if self.controller.profile.camera.zoom_detent == detent {
            return false;
        }
        self.controller.profile.camera.zoom_detent = detent;
        self.zoom_detent_accum = 0.;
        self.invalidate_frame();
        true
    }

    /// Set the node hit rule used by the next rectangular selection update.
    pub fn set_marquee_selection_mode(&mut self, mode: crate::MarqueeSelectionMode) -> bool {
        if self.controller.profile.interaction.marquee_selection_mode == mode {
            return false;
        }
        self.controller.profile.interaction.marquee_selection_mode = mode;
        self.invalidate_frame();
        true
    }

    /// Include authored edges and structural branches in rectangular selection.
    pub fn set_marquee_select_edges(&mut self, enabled: bool) -> bool {
        if self.controller.profile.interaction.marquee_select_edges == enabled {
            return false;
        }
        self.controller.profile.interaction.marquee_select_edges = enabled;
        self.invalidate_frame();
        true
    }

    /// Updates the visible resize chrome and edge-hit band style in place without cancelling
    /// active animations or gestures.
    pub fn set_resize_handle_style(&mut self, style: crate::ResizeHandleStyle) -> bool {
        let mut scene = self.profile().scene;
        if scene.resize_handle_style == style {
            return false;
        }
        scene.resize_handle_style = style;
        self.set_scene_settings(scene);
        true
    }

    /// Updates how perimeter node connect handles respond to pointer clicks and drags in place
    /// without cancelling active animations or gestures.
    pub fn set_connect_trigger_mode(&mut self, mode: crate::ConnectTriggerMode) -> bool {
        if self.controller.profile.connection.node_handle_trigger == mode {
            return false;
        }
        self.controller.profile.connection.node_handle_trigger = mode;
        true
    }

    /// Toggles perimeter node connect handles in place without cancelling active animations
    /// or gestures.
    pub fn set_show_node_connect_handles(&mut self, show: bool) -> bool {
        if self.controller.profile.connection.show_node_connect_handles == show {
            return false;
        }
        self.controller.profile.connection.show_node_connect_handles = show;
        self.controller.clear_connect_handle_hover();
        self.refresh_optical();
        self.view.advance_scene_rev();
        self.hit_stamp = None;
        self.invalidate_frame();
        true
    }

    /// Updates when perimeter node connect handles become visible in place without cancelling
    /// active animations or gestures.
    pub fn set_node_connect_handle_visibility(
        &mut self,
        visibility: crate::NodeConnectHandleVisibility,
    ) -> bool {
        if self
            .controller
            .profile
            .connection
            .node_connect_handle_visibility
            == visibility
        {
            return false;
        }
        self.controller
            .profile
            .connection
            .node_connect_handle_visibility = visibility;
        self.controller.clear_connect_handle_hover();
        self.refresh_optical();
        self.view.advance_scene_rev();
        self.hit_stamp = None;
        self.invalidate_frame();
        true
    }

    /// Updates the optional modifier-drag-to-connect policy on node bodies in place without
    /// cancelling active animations or gestures.
    pub fn set_node_body_connect_modifier(
        &mut self,
        modifier: crate::NodeBodyConnectModifier,
    ) -> bool {
        if self
            .controller
            .profile
            .connection
            .node_body_connect_modifier
            == modifier
        {
            return false;
        }
        self.controller
            .profile
            .connection
            .node_body_connect_modifier = modifier;
        if self.body_connect_hover
            && !self
                .last_sample
                .is_some_and(|(sample, _)| modifier.matches(sample.modifiers))
        {
            self.body_connect_hover = false;
            self.mark_redraw();
        }
        true
    }

    /// Returns `true` when an interactive wire connection or reconnect gesture is active
    /// (including click-armed wires started via [`Self::begin_connect_from_node`] or
    /// [`Self::begin_connect_from_port`]).
    #[must_use]
    pub fn is_connecting(&self) -> bool {
        self.controller.is_connecting()
    }

    fn programmatic_connect_sample(&self) -> Option<(PointerSample, Option<ViewRect>)> {
        let viewport = ViewRect::new(crate::ViewPoint::default(), self.viewport_size);
        self.last_sample.filter(|(sample, _)| {
            sample.view_pos.is_finite()
                && (!viewport.is_positive_finite() || viewport.contains_point(sample.view_pos))
        })
    }

    /// Starts an interactive click-connect wire from `node`, optionally anchored to `side`.
    ///
    /// The wire follows the pointer with live target snapping and validation until the user
    /// clicks a valid target, clicks empty space, presses `Escape`, or right-clicks to cancel.
    /// Works even when `show_node_connect_handles` is `false`, enabling zero-handle connection
    /// flows from floating card toolbars, context menus, or keyboard shortcuts.
    pub fn begin_connect_from_node<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        side: Option<crate::HandlePosition>,
    ) -> CanvasEffects {
        self.sync(source);
        if self.tool_mode() == ToolMode::Passthrough {
            return self.finish_effects(CanvasEffects::default());
        }
        let policy = source.policy();
        if policy.is_read_only() {
            let mut effects = self.cancel_gesture();
            self.report_outcome(
                &mut effects,
                crate::ApplyOutcome::Rejected(crate::CommitError::ReadOnly),
            );
            effects.consumed = true;
            return self.finish_effects(effects);
        }
        let Some(rect) = source
            .node(node)
            .filter(|_| self.view.is_node_effectively_visible(node))
            .and_then(|_| self.view.node_rect(source, node))
        else {
            return self.finish_effects(CanvasEffects::default());
        };
        let fallback_canvas = side
            .and_then(|s| rect.side_anchor(s, 0.5))
            .or_else(|| rect.center())
            .unwrap_or(rect.origin);
        let preserved_sample = self.programmatic_connect_sample();
        let initial_canvas = preserved_sample
            .and_then(|(sample, _)| sample.view_pos.to_canvas_point(self.viewport()))
            .unwrap_or(fallback_canvas);
        let preserved_occlusion = (self.over_overlay, self.over_occluder);
        let mut effects = self.cancel_gesture();
        if self.editing_node().is_some() {
            effects.redraw |= self.change_editing_node(None, crate::EditEndReason::Host);
        }
        let armed = self.controller.begin_programmatic_node_connect(
            source,
            &self.view,
            node,
            side,
            initial_canvas,
            &policy,
        );
        effects.merge(armed);
        if self.controller.is_connecting() {
            self.gesture_stamp = Some(DocumentStamp::of(source));
            self.last_sample = preserved_sample;
            (self.over_overlay, self.over_occluder) = preserved_occlusion;
        }
        let _ = self.controller.take_connect_side_changed();
        self.finish_effects(effects)
    }

    /// Starts an interactive click-connect wire from `port`.
    ///
    /// Follows the same live snapping, validation, and cancellation lifecycle as
    /// [`Self::begin_connect_from_node`].
    pub fn begin_connect_from_port<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        port: PortId,
    ) -> CanvasEffects {
        self.sync(source);
        if self.tool_mode() == ToolMode::Passthrough {
            return self.finish_effects(CanvasEffects::default());
        }
        let policy = source.policy();
        if policy.is_read_only() {
            let mut effects = self.cancel_gesture();
            self.report_outcome(
                &mut effects,
                crate::ApplyOutcome::Rejected(crate::CommitError::ReadOnly),
            );
            effects.consumed = true;
            return self.finish_effects(effects);
        }
        let Some(port_facts) = source
            .port(port)
            .filter(|p| self.view.is_node_effectively_visible(p.node))
        else {
            return self.finish_effects(CanvasEffects::default());
        };
        let fallback_canvas = self
            .view
            .port_anchor(source, port)
            .map(|a| a.point)
            .or_else(|| {
                self.view
                    .node_rect(source, port_facts.node)
                    .and_then(|rect| rect.center())
            })
            .unwrap_or_default();
        let preserved_sample = self.programmatic_connect_sample();
        let initial_canvas = preserved_sample
            .and_then(|(sample, _)| sample.view_pos.to_canvas_point(self.viewport()))
            .unwrap_or(fallback_canvas);
        let preserved_occlusion = (self.over_overlay, self.over_occluder);
        let mut effects = self.cancel_gesture();
        if self.editing_node().is_some() {
            effects.redraw |= self.change_editing_node(None, crate::EditEndReason::Host);
        }
        let armed = self.controller.begin_programmatic_port_connect(
            source,
            &self.view,
            port,
            initial_canvas,
            &policy,
        );
        effects.merge(armed);
        if self.controller.is_connecting() {
            self.gesture_stamp = Some(DocumentStamp::of(source));
            self.last_sample = preserved_sample;
            (self.over_overlay, self.over_occluder) = preserved_occlusion;
        }
        let _ = self.controller.take_connect_side_changed();
        self.finish_effects(effects)
    }

    /// Switches between persistent document coordinates and pane-local projected views in place
    /// and cancels an active drag if the new policy disables internal drops.
    pub fn set_layout_coordinate_policy(&mut self, policy: crate::LayoutCoordinatePolicy) -> bool {
        if self.controller.profile.interaction.layout_coordinate_policy == policy {
            return false;
        }
        self.controller.profile.interaction.layout_coordinate_policy = policy;
        let changes = self
            .view
            .sync_view_interaction_policy(&self.controller.profile);
        self.cancel_disabled_projected_drag();
        let _ = self.apply_resting_changes(changes, false);
        self.view.clear_drop_labels();
        self.drop_probe_dirty = true;
        self.hit_stamp = None;
        self.invalidate_frame();
        true
    }

    /// Updates how clicking an offscreen indicator pill behaves in place without cancelling
    /// active animations or gestures.
    pub fn set_offscreen_indicator_click_policy(
        &mut self,
        policy: crate::OffscreenIndicatorClickPolicy,
    ) -> bool {
        if self
            .controller
            .profile
            .interaction
            .offscreen_indicator_click_policy
            == policy
        {
            return false;
        }
        self.controller
            .profile
            .interaction
            .offscreen_indicator_click_policy = policy;
        true
    }

    fn reconstrain_camera(&mut self) {
        self.overscroll_return = false;
        self.zoom_detent_accum = 0.;
        let camera = self.camera_settings(self.viewport_size);
        let before = self.viewport();
        let old_target = self.animator.target();
        self.animator.reconstrain(before, camera);
        if let Some((node, target)) = self.keyboard_reveal
            && old_target == Some(target)
        {
            self.keyboard_reveal = self.animator.target().map(|next| (node, next));
        }
        let effects = self.update_viewport(before, crate::ChangeOrigin::Programmatic);
        self.reconcile_without_effects(effects);
    }

    /// Updates safe-area insets in place without cancelling active camera motion or gestures.
    pub fn set_safe_insets(&mut self, insets: crate::ViewInsets) -> bool {
        let insets = insets.sanitized();
        if self.controller.profile.camera.safe_insets == insets {
            return false;
        }
        self.controller.profile.camera.safe_insets = insets;
        self.occluder_rev = self.occluder_rev.wrapping_add(1);
        self.drop_probe_dirty = true;
        self.invalidate_frame();
        true
    }

    /// Replaces this pane's shortcuts without changing the profile or active gestures.
    pub fn set_keymap_overrides(&mut self, overrides: crate::KeymapOverrides) {
        self.keymap = overrides;
    }

    #[must_use]
    pub fn keymap_overrides(&self) -> &crate::KeymapOverrides {
        &self.keymap
    }

    pub fn keymap_overrides_mut(&mut self) -> &mut crate::KeymapOverrides {
        &mut self.keymap
    }

    /// Updates input bindings in place without cancelling active animations or pointer gestures.
    pub fn set_input_bindings(&mut self, bindings: crate::InputBindings) -> bool {
        if self.controller.profile.bindings == bindings {
            return false;
        }
        self.controller.profile.bindings = bindings;
        if !bindings.space_left_pan {
            self.end_mid_gesture_pan();
        }
        true
    }

    /// Updates context-menu enablement in place without cancelling active animations or gestures.
    pub fn set_context_menu_enabled(&mut self, enabled: bool) -> bool {
        if self.controller.profile.bindings.context_menu == enabled {
            return false;
        }
        self.controller.profile.bindings.context_menu = enabled;
        true
    }

    /// Updates grid snap in place without cancelling active animations or pointer gestures.
    pub fn set_grid_snap(&mut self, snap: Option<CanvasSize>) -> bool {
        if self.controller.profile.gestures.grid_snap == snap {
            return false;
        }
        self.controller.profile.gestures.grid_snap = snap;
        true
    }

    /// Updates alignment snap tolerance in place without cancelling active animations or gestures.
    pub fn set_alignment_snap(&mut self, tolerance_px: Option<f32>) -> bool {
        if self.controller.profile.gestures.alignment_snap_px == tolerance_px {
            return false;
        }
        self.controller.profile.gestures.alignment_snap_px = tolerance_px;
        true
    }

    /// Toggles interactive edge bend handles in place without cancelling active animations or gestures.
    pub fn set_show_bend_handles(&mut self, show: bool) -> bool {
        if self.controller.profile.scene.show_bend_handles == show {
            return false;
        }
        self.controller.profile.scene.show_bend_handles = show;
        self.view.advance_scene_rev();
        self.view.clear_drop_labels();
        self.hit_stamp = None;
        self.invalidate_frame();
        true
    }

    /// Rebuild transient scene and gesture state for a new profile. The next sync
    /// rebuilds geometry using the retained document-local view state.
    pub fn reset_profile_preserving_view(&mut self, profile: CanvasProfile) {
        self.cancel_gesture();
        self.change_editing_node(None, crate::EditEndReason::Host);
        let mut fresh = Self::new(profile);
        fresh.protocol = self.protocol;
        fresh.view.pending_frame.1 = self.view.pending_frame.1;
        fresh.reported_timer = self.reported_timer;
        fresh.document = self.document;
        fresh.settle_generation = self.settle_generation.wrapping_add(1);
        fresh.system_reduce_motion = self.system_reduce_motion;
        fresh.host_reduce_motion = self.host_reduce_motion;
        fresh.configure_motion();
        fresh.viewport_size = self.viewport_size;
        fresh.frame_rev = self.frame_rev;
        fresh.occluder_rev = self.occluder_rev.wrapping_add(1);
        fresh.controller.tool_mode = self.tool_mode();
        fresh.external_text_editing = self.external_text_editing;
        fresh.release_pending = self.release_pending;
        fresh.pending_events = std::mem::take(&mut self.pending_events);
        fresh.keymap = std::mem::take(&mut self.keymap);
        fresh.occluders = std::mem::take(&mut self.occluders);
        fresh.minimap_override = self.minimap_override;
        fresh.minimap_padding_px = self.minimap_padding_px;
        fresh.animated_edges_visible = self.animated_edges_visible;
        fresh
            .viewport_settle
            .set_delay_secs(self.viewport_settle.delay_secs());
        fresh.view.inherit_state(&mut self.view);
        let _ = fresh
            .view
            .sync_view_interaction_policy(&fresh.controller.profile);
        fresh.view.viewport = fresh
            .camera_settings(fresh.viewport_size)
            .constrain(self.viewport())
            .unwrap_or(fresh.viewport());
        fresh
            .viewport_settle
            .reset(fresh.viewport(), fresh.viewport_size);
        *self = fresh;
    }

    pub fn set_profile(&mut self, mut profile: CanvasProfile) -> CanvasEffects {
        profile.scene.structural_connectors = self
            .view
            .validated_connectors(profile.scene.structural_connectors);
        if *self.profile() == profile {
            return self.finish_effects(CanvasEffects::default());
        }
        let mut effects = self.cancel_gesture();
        self.clear_space_pan();
        self.hit_stamp = None;
        self.view.summary_bracket_shape = profile.scene.summary_bracket_shape;
        self.controller.profile = profile;
        self.configure_motion();
        self.view.clear_drop_labels();
        self.view
            .set_min_node_hit_size(profile.scene.min_node_hit_size_px);
        self.view.detach_structural_edges = profile.gestures.structural_edge_delete_detaches_branch;
        self.view.configure_connectors(
            profile.scene.structural_connectors,
            profile.drop.orientation,
        );
        self.view
            .set_parallel_edge_spacing(profile.scene.parallel_edge_spacing);
        self.view
            .set_side_anchor_fan_out(profile.scene.side_anchor_fan_out);
        self.view
            .set_min_measured_port_hit_size(profile.scene.min_measured_port_hit_size_px);
        self.view
            .set_collapsed_container_sizing(profile.scene.collapsed_container_sizing);
        let changes = self.view.sync_view_interaction_policy(&profile);
        let _ = self.apply_resting_changes(changes, false);
        self.animator.cancel();
        effects.events.extend(
            self.update_viewport(self.viewport(), crate::ChangeOrigin::Programmatic)
                .events,
        );
        effects.redraw = true;
        self.finish_effects(effects)
    }

    #[must_use]
    pub const fn tool_mode(&self) -> ToolMode {
        self.controller.tool_mode
    }

    pub fn set_tool_mode(&mut self, tool: ToolMode) -> CanvasEffects {
        if tool == self.tool_mode() {
            return self.finish_effects(CanvasEffects::default());
        }
        let mut effects = self.cancel_gesture();
        effects.events.push(crate::CanvasEvent::ToolModeChanged {
            previous: self.tool_mode(),
            current: tool,
        });
        self.controller.tool_mode = tool;
        effects.redraw = true;
        self.invalidate_frame();
        self.finish_effects(effects)
    }

    #[must_use]
    pub const fn document(&self) -> Option<GraphId> {
        match self.document {
            Some(key) => Some(key.source_id()),
            None => None,
        }
    }

    #[must_use]
    pub const fn document_key(&self) -> Option<crate::DocumentKey> {
        self.document
    }

    /// Reserves keyboard and clipboard input for a host text editor.
    pub fn set_external_text_editing(&mut self, active: bool) -> CanvasEffects {
        self.external_text_editing = active;
        let mut effects = CanvasEffects::default();
        if active {
            effects.redraw = self.end_mid_gesture_pan();
            if matches!(self.pointer, Some(HeldPointer::CustomPrimary { .. })) {
                let redraw = effects.redraw;
                effects = self.cancel_gesture();
                effects.redraw |= redraw;
            }
        }
        self.finish_effects(effects)
    }

    #[must_use]
    pub const fn is_external_text_editing(&self) -> bool {
        self.external_text_editing
    }

    #[must_use]
    pub const fn is_text_editing(&self) -> bool {
        self.external_text_editing || self.edit.is_some()
    }

    #[must_use]
    pub fn captured_button(&self) -> Option<PointerButton> {
        self.pointer.map(HeldPointer::button)
    }

    /// Whether the pointer is held down to drag the minimap.
    #[must_use]
    pub fn is_minimap_dragging(&self) -> bool {
        matches!(self.pointer, Some(HeldPointer::MiniMap(_)))
    }

    /// Whether a pointer is captured or a controller gesture is in progress.
    #[must_use]
    pub fn has_active_gesture(&self) -> bool {
        self.captured_button().is_some() || !self.controller.is_idle()
    }

    fn dragging_branch(&self) -> bool {
        matches!(
            self.pointer,
            Some(HeldPointer::Branch {
                dragged: true,
                can_reparent: true,
                ..
            })
        )
    }
    fn auto_pan_active(&self, sample: PointerSample, panel: Option<ViewRect>) -> bool {
        self.mid_gesture_pan.is_none()
            && !self.awaiting_drop_label_publish
            && self
                .controller
                .auto_pan_active_for(&self.view, sample, self.dragging_branch())
            && !self.pointer_occluded(sample.view_pos, sample.viewport_size, panel)
    }

    #[must_use]
    pub fn pane_id(&self) -> PaneId {
        self.view.pane_id()
    }
    pub fn frame_protocol_counters(&self) -> FrameProtocolCounters {
        self.protocol
    }
    pub fn frame_protocol_status(&self) -> FrameProtocolStatus {
        FrameProtocolStatus {
            counters: self.protocol,
            awaiting_hit_publish: self.awaiting_hit_publish,
            awaiting_drop_label_publish: self.awaiting_drop_label_publish,
        }
    }
    /// Pending publication obligations survive a counter reset.
    pub fn reset_frame_protocol_counters(&mut self) {
        self.protocol = Default::default();
    }

    pub fn diagnostics(&self) -> CanvasDiagnostics {
        let mut snapshot = CanvasDiagnostics {
            frame_protocol: self.protocol,
            last_frame: self.last_stats,
            geometry_reuse_hits: self.buffers.geometry_reuse_hits,
            geometry_pool_misses: self.buffers.geometry_pool_misses,
            retained_snapshot_fallbacks: self.buffers.retained_snapshot_fallbacks,
            native_hits_pool_misses: self.buffers.native_hits_pool_misses,
            arena_growths: self.buffers.arena_growths,
            needs_tick: self.tick_breakdown(),
            ..Default::default()
        };
        self.view.collect_diagnostics(&mut snapshot);
        snapshot
    }

    pub fn wake_demand(&self) -> CanvasWake {
        CanvasWake {
            redraw: self.dirty_redraw != self.presented_redraw,
            motion: self.tick_breakdown(),
            settle: self.pending_viewport_settle_wake(),
        }
    }
    pub fn set_animated_edges_visible(&mut self, active: bool) {
        if self.animated_edges_visible != active {
            self.animated_edges_visible = active;
            if active && !self.is_motion_disabled() {
                self.mark_redraw();
            }
        }
    }
    pub(super) fn bump_settle_generation(&mut self) {
        self.settle_generation = self.settle_generation.wrapping_add(1);
    }
    // Runtime settings can end a temporary pan without a release sample or source.
    fn end_mid_gesture_pan(&mut self) -> bool {
        let temporary = self.mid_gesture_pan.is_some();
        let held = self.clear_space_pan();
        if temporary {
            let mut effects = CanvasEffects::default();
            self.return_overscroll(&mut effects);
            self.pending_gesture_camera_sync =
                self.controller.follows_camera() || self.dragging_branch();
            effects.redraw = true;
            self.reconcile_without_effects(effects);
        }
        held || temporary
    }

    pub(super) fn clear_space_pan(&mut self) -> bool {
        self.mid_gesture_pan = None;
        self.space_pan_key = None;
        std::mem::take(&mut self.space_held)
    }
    fn mark_redraw(&mut self) {
        self.dirty_redraw = self.dirty_redraw.wrapping_add(1)
    }
    pub fn tick_breakdown(&self) -> NeedsTickBreakdown {
        NeedsTickBreakdown {
            deferred_routes: self.deferred_routes,
            route_progress: self.deferred_routes
                && self.profile().frame_budget.max_dirty_routes_per_frame != Some(0),
            animated_edges: self.animated_edges_visible && !self.is_motion_disabled(),
            viewport_animation: self.animator.is_active(),
            optical_animation: self.optical.active(),
            exit_ghost_animation: self.exiting.active(),
            layout_animation: self.layout_animator.is_active(),
            preview_animation: self.preview_animator.is_active(),
            drag_auto_pan: self
                .last_sample
                .is_some_and(|(sample, panel)| self.auto_pan_active(sample, panel)),
        }
    }

    /// Hosts should send another tick while any physical or paint-only channel is active.
    #[must_use]
    pub fn needs_visual_frame(&self) -> bool {
        self.tick_breakdown().needs_visual_frame()
    }

    #[must_use]
    pub const fn viewport_size(&self) -> ViewSize {
        self.viewport_size
    }

    #[must_use]
    pub fn peek_restore(&self) -> Option<&crate::RevealRestore> {
        self.peek_restore.as_ref()
    }

    /// Physical motion only. Optical fades and exiting snapshots have no input geometry.
    #[must_use]
    pub fn needs_tick(&self) -> bool {
        self.tick_breakdown().needs_tick()
    }

    /// `true` while the camera is actively panning, minimap-dragging, edge auto-panning, or
    /// running a [`ViewportAnimator`] transition, or awaiting the settle deadline.
    #[must_use]
    pub fn is_viewport_moving(&self) -> bool {
        self.camera_active() || self.viewport_settle.is_pending()
    }

    #[must_use]
    pub fn is_camera_active(&self) -> bool {
        self.camera_active()
    }

    #[must_use]
    pub fn is_viewport_settling(&self) -> bool {
        !self.camera_active() && self.viewport_settle.is_pending()
    }

    fn camera_active(&self) -> bool {
        self.animator.is_active()
            || self.mid_gesture_pan.is_some()
            || self.controller.is_panning()
            || self.is_minimap_dragging()
            || self
                .last_sample
                .is_some_and(|(sample, panel)| self.auto_pan_active(sample, panel))
    }

    #[must_use]
    pub fn viewport_motion_kind(&self) -> crate::ViewportMotionKind {
        use crate::ViewportMotionKind;
        let tracked = self.viewport_settle.viewport_motion_kind();
        let animated = self.animator.viewport_motion_kind();
        if tracked == ViewportMotionKind::Zooming || animated == ViewportMotionKind::Zooming {
            ViewportMotionKind::Zooming
        } else if self.camera_active() || tracked == ViewportMotionKind::Panning {
            ViewportMotionKind::Panning
        } else {
            ViewportMotionKind::Idle
        }
    }

    #[must_use]
    pub fn is_zooming(&self) -> bool {
        self.viewport_motion_kind() == crate::ViewportMotionKind::Zooming
    }

    /// Reports whether live raster re-rendering should remain frozen to preserve cached textures
    /// during active zoom or camera motion.
    #[must_use]
    pub fn is_raster_frozen(&self) -> bool {
        self.is_zooming() || self.is_camera_active()
    }

    #[must_use]
    pub fn is_panning(&self) -> bool {
        self.viewport_motion_kind() == crate::ViewportMotionKind::Panning
    }

    #[must_use]
    pub const fn settled_zoom(&self) -> f32 {
        self.viewport_settle.settled_zoom()
    }

    #[must_use]
    pub fn zoom_scale_ratio(&self) -> f32 {
        let ratio = self.viewport().zoom / self.settled_zoom();
        if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            1.0
        }
    }

    /// Configures the quiescence delay used by the core viewport-settle tracker.
    pub fn set_viewport_settle_delay_secs(&mut self, delay_secs: f32) {
        let old = self.viewport_settle.delay_secs();
        self.viewport_settle.set_delay_secs(delay_secs);
        if self.viewport_settle.is_pending() && old != self.viewport_settle.delay_secs() {
            if self.viewport_settle.delay_secs() == 0.0 {
                self.reconcile_without_effects(CanvasEffects::default());
            } else {
                self.bump_settle_generation();
            }
        }
    }

    /// Replace the host timer when its generation changes. A zero-delay wake
    /// delivers an already settled snapshot from a setter with no effects return.
    /// It does not imply motion or require a frame tick.
    #[must_use]
    pub fn pending_viewport_settle_wake(&self) -> Option<crate::ViewportSettleWake> {
        let delay_secs = if self.viewport_settle.is_pending() {
            self.viewport_settle.delay_secs()
        } else {
            self.pending_settled?;
            0.0
        };
        Some(crate::ViewportSettleWake::new(
            self.document,
            self.settle_generation,
            delay_secs,
        ))
    }

    /// Ignores callbacks from superseded requests, including those for a previous document.
    pub fn on_viewport_settle_timer_elapsed_for(&mut self, generation: u64) -> CanvasEffects {
        let mut out = CanvasEffects::default();
        self.on_viewport_settle_timer_elapsed_for_into(generation, &mut out);
        out
    }

    /// Deliver the latest host timer requested by `CanvasEffects::viewport_timer`.
    pub fn on_viewport_settle_timer_elapsed(&mut self) -> CanvasEffects {
        let mut out = CanvasEffects::default();
        self.deliver_settle_into(&mut out);
        out
    }

    /// Deliver a generation-checked timer with reusable event storage.
    pub fn on_viewport_settle_timer_elapsed_for_into(
        &mut self,
        generation: u64,
        out: &mut CanvasEffects,
    ) {
        out.clear();
        if generation == self.settle_generation && self.pending_viewport_settle_wake().is_some() {
            self.deliver_settle_into(out);
        }
    }
    fn deliver_settle_into(&mut self, effects: &mut CanvasEffects) {
        self.flush_settle(effects);
        *effects = self.finish_effects(std::mem::take(effects));
    }

    fn flush_settle(&mut self, effects: &mut CanvasEffects) {
        if self.pending_viewport_settle_wake().is_some() {
            self.bump_settle_generation();
        }
        let active = self.camera_active();
        let settled = self
            .viewport_settle
            .on_timer_elapsed(self.viewport(), self.viewport_size, self.lod(), active)
            .or(self.pending_settled.take().filter(|_| !active));
        if let Some(settled) = settled {
            self.resume_camera_hover();
            effects
                .events
                .push(crate::CanvasEvent::ViewportSettled(settled));
            effects.redraw = true;
            self.invalidate_frame();
        }
    }

    #[must_use]
    pub fn has_active_modal_state(&self) -> bool {
        self.pointer.is_some()
            || !self.controller.is_idle()
            || self.is_text_editing()
            || self.is_peek_reveal_active()
            || self.is_camera_preview_active()
    }

    #[must_use]
    pub fn hovered_part(&self) -> Option<crate::CanvasPart> {
        self.controller.hovered_part()
    }

    /// `true` while [`LayoutAnimator`] is interpolating node positions or container sizes.
    #[must_use]
    pub fn is_layout_animating(&self) -> bool {
        self.is_layout_transition_active() || self.is_drag_preview_animating()
    }

    #[must_use]
    pub fn is_layout_transition_active(&self) -> bool {
        self.layout_animator.is_active()
    }

    #[must_use]
    pub fn is_drag_preview_animating(&self) -> bool {
        self.preview_animator.is_active()
    }

    /// World position under the last pointer sample, including custom tool hover.
    #[must_use]
    pub fn hovered_canvas_point(&self) -> Option<CanvasPoint> {
        self.viewport()
            .canvas_point_at_screen(self.last_sample?.0.view_pos)
    }

    /// Resolves the active semantic level-of-detail tier from the current zoom and scene profile.
    #[must_use]
    pub fn lod(&self) -> NodeLod {
        self.layout_options(self.viewport_size)
            .resolve_lod(self.view.viewport.zoom)
    }

    #[must_use]
    pub fn lod_for_zoom(&self, zoom: f32) -> NodeLod {
        self.profile().scene.resolve_lod(zoom)
    }

    fn layout_options(&self, size: ViewSize) -> crate::RenderLayoutOptions {
        self.profile()
            .scene
            .layout_options(size)
            .with_previous_lod(self.last_lod)
            .with_editing_node(self.editing_node())
    }

    /// Override a card's presentation independently of the scene's zoom tier.
    pub fn set_node_lod_override(&mut self, node: NodeId, lod: Option<NodeLod>) -> bool {
        let changed = self.view.set_node_lod_override(node, lod);
        if changed {
            self.invalidate_frame();
        }
        changed
    }

    pub fn clear_node_lod_overrides(&mut self) {
        let before = self.view.scene_rev();
        self.view.clear_node_lod_overrides();
        if self.view.scene_rev() != before {
            self.invalidate_frame();
        }
    }

    #[must_use]
    pub const fn editing_node(&self) -> Option<NodeId> {
        if let Some(edit) = self.edit {
            Some(edit.node)
        } else {
            None
        }
    }

    /// Advances whenever an editor opens, closes, or changes, even if its events are drained.
    /// Compare this token on the same engine to reject stale asynchronous completions.
    #[must_use]
    pub const fn edit_generation(&self) -> u64 {
        self.edit_generation
    }

    /// Called by the host only once an editor actually mounts, or to signal that it closed.
    pub fn set_editing_node(&mut self, node: Option<NodeId>) {
        self.change_editing_node(node, crate::EditEndReason::Host);
    }

    /// Report that a host editor has mounted for a visible node.
    pub fn begin_edit(&mut self, node: NodeId) -> CanvasEffects {
        let redraw = self.view.is_node_effectively_visible(node)
            && self.change_editing_node(Some(node), crate::EditEndReason::Host);
        self.finish_effects(CanvasEffects {
            redraw,
            ..Default::default()
        })
    }

    /// Close the active editor. Pass the native editor's focus ownership before unmounting.
    pub fn end_edit(
        &mut self,
        reason: crate::EditEndReason,
        policy: crate::EndEditFocusPolicy,
        editor_owned_focus: bool,
    ) -> CanvasEffects {
        use crate::EndEditFocusPolicy;
        let mut effects = CanvasEffects::default();
        if self.change_editing_node(None, reason) {
            effects.redraw = true;
            if policy == EndEditFocusPolicy::RequestCanvas
                || (policy == EndEditFocusPolicy::RestoreIfOwned && editor_owned_focus)
            {
                effects.focus = crate::FocusEffect::RequestCanvas;
            }
        }
        self.finish_effects(effects)
    }

    fn change_editing_node(&mut self, node: Option<NodeId>, reason: crate::EditEndReason) -> bool {
        let next = node
            .filter(|&id| self.view.is_node_effectively_visible(id))
            .map(|node| EditState {
                node,
                focus_root: self.view.focus_root(),
                collapsed: self.view.is_collapsed(node),
            });
        if next.is_some() {
            self.end_mid_gesture_pan();
        }
        if self.edit != next {
            if next.is_some() && matches!(self.pointer, Some(HeldPointer::CustomPrimary { .. })) {
                self.cancel_gesture();
            }
            self.edit = next;
            self.observe_editor(reason);
            self.clicks.clear();
            self.hit_stamp = None;
            self.invalidate_frame();
            return true;
        }
        false
    }

    fn observe_editor(&mut self, reason: crate::EditEndReason) {
        let current = self.editing_node();
        let previous = std::mem::replace(&mut self.observed_editor, current);
        if previous != current {
            self.edit_generation = self.edit_generation.wrapping_add(1);
            self.pending_events
                .push(crate::CanvasEvent::EditingNodeChanged {
                    previous,
                    current,
                    reason,
                });
        }
    }

    /// Build an independent planning view from current facts and view-local geometry.
    /// Does not copy route caches, hit plans, gestures or history.
    #[must_use]
    pub fn spatial_projection<S: GraphSource + ?Sized>(&self, source: &S) -> Box<Self> {
        let mut projection = Box::new(Self::new(*self.profile()));
        let same = self.document == Some(source.document_key());
        projection.set_viewport_size(self.viewport_size);
        projection.set_viewport(if same {
            self.viewport_destination()
        } else {
            self.viewport()
        });
        projection.set_occluders(self.occluders());
        projection.set_minimap_override(Some(self.minimap_panel_rect()), None);
        if same {
            projection.view.seed_projection(source, &self.view);
        }
        projection.sync(source);
        if same
            && (self.view.is_projected_view()
                || projection.view.focus_root() == self.view.focus_root())
        {
            projection
                .view
                .copy_projection_overrides(source, &self.view);
        }
        projection
    }

    /// Unversioned sources always require a fresh spatial projection.
    #[must_use]
    pub fn is_spatially_synced_with<S: GraphSource + ?Sized>(&self, source: &S) -> bool {
        self.document == Some(source.document_key()) && self.view.is_spatially_synced_with(source)
    }

    /// Synchronizes the view; changing document invalidates all document-bound transient state.
    /// The next dispatch releases any previously requested native capture.
    pub fn sync<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.sync_with_validator(source, None);
    }

    fn sync_with_validator<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        validator: Option<crate::ConnectionValidator<'_>>,
    ) {
        let stamp = DocumentStamp::of(source);
        let revisions = stamp.known_revisions();
        let spatial = Some(stamp.spatial_key());
        if self.document != Some(stamp.key) {
            self.spatial_stamp = None;
            self.pending_events
                .retain(|event| matches!(event, crate::CanvasEvent::CustomPointer(_)));
            self.cancel_gesture();
            self.controller.on_pointer_leave();
            self.snap_overscroll_to_constraints();
            self.animator.cancel();
            self.pending_hover_refresh = false;
            self.hover_suppressed_by_camera = false;
            self.bump_settle_generation();
            self.pending_settled = None;
            self.optical = Default::default();
            self.exiting = Default::default();
            self.configure_motion();
            self.viewport_settle
                .reset(self.viewport(), self.viewport_size);
            self.layout_animator.clear();
            self.preview_animator.clear();
            self.viewport_history.clear();
            self.camera_preview_start = None;
            self.peek_restore = None;
            self.change_editing_node(None, crate::EditEndReason::DocumentChanged);
            if self.document.is_some() {
                self.external_text_editing = false;
            }
            self.clear_space_pan();
            self.overlays.clear();
            self.hit_stamp = None;
            self.text_surface = None;
            self.last_lod = None;
            if self.document.is_some() {
                self.view.clear_node_lod_overrides();
            }
            self.minimap_cache = None;
            self.native_indicators = false;
            self.document = Some(stamp.key);
        }
        if self.synced_revisions != revisions
            && matches!(
                self.pointer,
                Some(
                    HeldPointer::Click {
                        part: crate::CanvasPart::EdgeLabel { .. },
                        ..
                    } | HeldPointer::RightClickOrPan {
                        part: crate::CanvasPart::EdgeLabel { .. },
                        ..
                    }
                )
            )
        {
            // A label slot can be reused by a different label after an edit.
            self.cancel_gesture();
        }
        let before = self.view.scene_rev();
        let policy = source.policy();
        // An unversioned sync closes publication. Keep the last snapshot readable
        // until the full spatial diff or the host invalidates its geometry.
        if revisions.is_none() {
            self.last_frame_rev = None;
        }
        if self.graph_policy != Some(policy) || self.synced_revisions != revisions {
            self.invalidate_native_hits();
        }
        if policy.is_read_only() && self.controller.has_document_gesture() {
            self.cancel_gesture();
        }
        let previous = self.snapshot_if_topology_changed(stamp);
        if self.spatial_stamp != spatial || revisions.is_none() {
            self.prune_layout_roots(source);
        }
        self.view.sync_graph(source);
        if let Some(previous) = previous {
            self.finish_projection(source, previous);
        }
        if self.view.scene_rev() != before
            && matches!(
                self.pointer,
                Some(
                    HeldPointer::Click {
                        part: crate::CanvasPart::EdgeLabel { .. },
                        ..
                    } | HeldPointer::RightClickOrPan {
                        part: crate::CanvasPart::EdgeLabel { .. },
                        ..
                    }
                )
            )
        {
            self.cancel_gesture();
        }
        if self.view.scene_rev() != before || self.spatial_stamp != spatial {
            self.text_surface = None;
        }
        if self.probed_labels != self.view.label_generation {
            self.probed_labels = self.view.label_generation;
            if self.controller.has_drop_preview() {
                self.drop_probe_dirty = true;
            }
        }
        if self.spatial_stamp != spatial
            || self.view.scene_rev() != before
            || self.synced_revisions != revisions
            || self.graph_policy != Some(policy)
            || self.drop_probe_dirty
        {
            self.refresh_drop_preview(source);
            self.invalidate_frame();
        }
        self.graph_policy = Some(policy);
        self.spatial_stamp = spatial;
        self.synced_revisions = revisions;
        self.prune_transients(source);
        self.flush_camera_sync(source, validator);
        if self.optical.emphasis_pending {
            self.refresh_emphasis(source);
        }
    }

    fn prune_transients<S: GraphSource + ?Sized>(&mut self, source: &S) {
        // Only cancel a flight we started for a keyboard target that disappeared.
        if let Some((node, destination)) = self.keyboard_reveal {
            if self.animator.target() != Some(destination) {
                self.keyboard_reveal = None;
            } else if !self.view.is_node_effectively_visible(node) {
                self.animator.cancel();
                self.keyboard_reveal = None;
            }
        }
        self.layout_animator.prune_missing(source);
        self.preview_animator.prune_missing(source);
        self.overlays.retain(|overlay| match overlay.owner {
            crate::OverlayOwner::None => true,
            crate::OverlayOwner::Node(node, _) => self.view.is_node_effectively_visible(node),
            crate::OverlayOwner::Edge(edge) => source.edge(edge).is_some_and(|e| {
                !e.hidden && self.view.resolve_effective_edge_endpoints(&e).is_some()
            }),
        });
        self.controller.prune_hover(source, &self.view);
        self.refresh_optical();
        self.optical.prune(&self.view, source);
        let pointer_lost = match self.pointer {
            Some(HeldPointer::Adornment { node, .. }) => {
                !self.view.is_node_effectively_visible(node)
            }
            Some(HeldPointer::Click { part, .. } | HeldPointer::RightClickOrPan { part, .. }) => {
                !self.pointer_part_still_valid(source, part)
            }
            _ => false,
        };
        if pointer_lost
            || self.controller.primary_hidden(&self.view)
            || self.controller.prune_connecting(source, &self.view)
        {
            self.cancel_gesture();
        }
        if let Some(edit) = self.edit {
            let collapsed = self.view.is_collapsed(edit.node);
            if self.view.focus_root() != edit.focus_root {
                self.change_editing_node(None, crate::EditEndReason::FocusRootChanged);
            } else if !self.view.is_node_effectively_visible(edit.node)
                || (collapsed && !edit.collapsed)
            {
                self.change_editing_node(None, crate::EditEndReason::TargetHidden);
            } else {
                self.edit = Some(EditState { collapsed, ..edit });
            }
        }
        // Remote receipt reconciliation can retire the editor before pruning.
        self.observe_editor(crate::EditEndReason::TargetHidden);
    }

    pub fn invalidate_measurements(&mut self, nodes: impl IntoIterator<Item = NodeId>) {
        let before = self.view.scene_rev();
        self.view.invalidate_measurements(nodes);
        self.measurements_invalidated(before);
    }

    pub fn invalidate_all_measurements(&mut self) {
        let before = self.view.scene_rev();
        self.view.invalidate_all_measurements();
        self.measurements_invalidated(before);
    }

    fn measurements_invalidated(&mut self, before: u64) {
        if self.view.scene_rev() != before {
            self.invalidate_native_hits();
            self.text_surface = None;
            self.drop_probe_dirty = true;
            self.invalidate_frame();
        }
    }

    pub(super) fn disarm_pointer_fallback(&mut self) {
        if let Some(pointer) = &mut self.pointer {
            pointer.clear_fallback();
        }
    }

    pub(super) fn pointer_part_still_valid<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        part: crate::CanvasPart,
    ) -> bool {
        let visible = |node| self.view.is_node_effectively_visible(node);
        let edge_visible = |edge| {
            source.edge(edge).is_some_and(|facts| {
                !facts.hidden && self.view.resolve_effective_edge_endpoints(&facts).is_some()
            })
        };
        match part.precise_target() {
            crate::HitTarget::Edge(edge)
            | crate::HitTarget::Bend(edge)
            | crate::HitTarget::Reconnect(edge, _) => edge_visible(edge),
            crate::HitTarget::EdgeLabel(edge, index) => {
                edge_visible(edge)
                    && self.view.has_label_slot(
                        edge,
                        index,
                        self.profile().scene.include_unlabeled_edge_labels,
                    )
            }
            crate::HitTarget::NodeAdornment(node, _)
            | crate::HitTarget::OffscreenIndicator(node)
            | crate::HitTarget::Node(node)
            | crate::HitTarget::SummaryBracket(node)
            | crate::HitTarget::Connect(node, _)
            | crate::HitTarget::Resize(node, _)
            | crate::HitTarget::DropBadge(node, _) => visible(node),
            crate::HitTarget::Port(port) => source.port(port).is_some_and(|p| visible(p.node)),
            crate::HitTarget::StructuralBranch(child) => {
                visible(child) && self.view.structural_route(child).is_some()
            }
            _ => true,
        }
    }

    /// Expire host regions and label drop targets together. For unversioned
    /// sources, call this after native content changes that leave geometry intact.
    pub fn invalidate_native_hits(&mut self) {
        self.disarm_pointer_fallback();
        self.view.clear_drop_labels();
        self.hit_stamp = None;
        self.hit_plan = None;
        self.last_frame_rev = None;
        self.saved_hits = self.buffers.empty.clone();
    }

    fn invalidate_frame(&mut self) {
        self.mark_redraw();
        self.presentation_rev = self.presentation_rev.wrapping_add(1);
        // Controllers can update view fields directly during a gesture.
        let revisions = self.view.revisions();
        if (self.observed_revisions.selection != revisions.selection
            || self.hit_stamp.is_none()
            || self.observed_revisions.geometry != revisions.geometry
            || !self.controller.is_idle())
            && self.observed_selection != self.view.selection
        {
            if self.observed_revisions.selection == revisions.selection {
                self.view.advance_selection();
            }
            if self.observed_selection.nodes != self.view.selection.nodes {
                self.clear_group_handle();
            }
            self.observed_selection.clone_from(&self.view.selection);
        }
        if self.observed_viewport != self.viewport() {
            if self.observed_revisions.camera == revisions.camera {
                self.view.advance_camera();
            }
            self.observed_viewport = self.viewport();
        }
        self.observed_revisions = self.view.revisions();
        if self.text_surface.is_some_and(|surface| {
            surface.scene != self.view.scene_rev() || surface.viewport != self.viewport()
        }) {
            self.text_surface = None;
        }
        self.frame_rev = self.frame_rev.wrapping_add(1);
        self.view.pending_frame.0 = None;
        self.last_frame_rev = None;
        self.recycle_input_plan();
        if self
            .hit_stamp
            .is_some_and(|stamp| stamp.presentation_active)
        {
            self.hit_stamp = None;
        }
    }

    /// The first valid size establishes a baseline. Later resizes share the camera
    /// settle wake. With zero delay the wake delivers the settled state immediately.
    pub fn set_viewport_size(&mut self, size: ViewSize) {
        if size.is_positive_finite() && size != self.viewport_size {
            self.text_surface = None;
            self.viewport_size = size;
            if let Some((sample, _)) = &mut self.last_sample {
                sample.viewport_size = size;
            }
            self.view.clear_drop_labels();
            self.reconstrain_camera();
            self.invalidate_frame();
        }
    }

    #[must_use]
    pub fn presentation<S: GraphSource + ?Sized>(&self, source: &S) -> InteractionPresentation {
        let mut p = InteractionPresentation::default();
        self.populate_presentation_into(source, &mut p);
        p
    }
    pub fn populate_presentation_into<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &mut InteractionPresentation,
    ) {
        if self.document != Some(source.document_key()) {
            presentation.clear();
            return;
        }
        self.controller
            .populate_presentation_into(source, &self.view, presentation);
        presentation.gesture_active |= self.pointer.is_some();
        presentation.cursor = self.resolved_cursor();
        if let Some(HeldPointer::Branch {
            child,
            dragged: true,
            can_reparent: true,
            ..
        }) = self.pointer
            && let Some((sample, _)) = self.last_sample
            && let Some(pos) = sample.view_pos.to_canvas_point(self.viewport())
        {
            presentation.branch_reconnect = Some((child, pos));
        }
        presentation.is_camera_active = self.is_camera_active();
        presentation.is_viewport_settling =
            !presentation.is_camera_active && self.viewport_settle.is_pending();
        presentation.is_viewport_moving =
            presentation.is_camera_active || presentation.is_viewport_settling;
        presentation.viewport_motion_kind = self.viewport_motion_kind();
        presentation.settled_zoom = self.settled_zoom();
        presentation.zoom_scale_ratio = self.zoom_scale_ratio();
        presentation.is_layout_animating = self.is_layout_animating();
        if presentation.is_layout_animating || !self.view.drag_preview_overrides.is_empty() {
            for (id, pos) in self.preview_animator.positions(None) {
                if !presentation.dragging_nodes.contains(&id) {
                    presentation.node_visual_overrides.entry(id).or_insert(pos);
                }
            }
            for (&id, &pos) in &self.view.drag_preview_overrides {
                if !presentation.dragging_nodes.contains(&id) {
                    presentation.node_visual_overrides.entry(id).or_insert(pos);
                }
            }
            self.add_layout_overrides(presentation);
            self.controller
                .refresh_connection_preview(source, &self.view, presentation);
        }
    }

    fn add_layout_overrides(&self, presentation: &mut InteractionPresentation) {
        for (id, pos) in self
            .layout_animator
            .positions(Some(crate::AnimationSource::DragPreview))
        {
            if !presentation.dragging_nodes.contains(&id) {
                presentation.node_visual_overrides.entry(id).or_insert(pos);
            }
        }
        for (id, size) in self.layout_animator.sizes() {
            presentation.node_size_overrides.entry(id).or_insert(size);
            if self.layout_animator.folding(id) {
                presentation.folding_containers.insert(id);
            }
        }
    }

    fn animated_hit_geometry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
    ) -> Option<std::sync::Arc<LiveGeometry>> {
        let (revision, previews) = self.view.preview_snapshot();
        if !self.layout_animator.is_active() {
            self.buffers.gesture = None;
            return (!previews.edges.ready.is_empty()).then(|| previews.clone());
        }
        let stamp = (self.layout_generation, self.view.scene_rev(), revision);
        if let Some(cached) = &self.buffers.gesture
            && cached.stamp == stamp
        {
            return Some(cached.geometry.clone());
        }
        let mut presentation = InteractionPresentation::default();
        self.add_layout_overrides(&mut presentation);
        let mut live = self.view.gesture_geometry(source, presentation);
        for (&id, route) in &previews.edges.ready {
            if let Some(deferred) = &mut live.edges.deferred {
                deferred.candidates.remove(&id);
            }
            live.edges.culled.remove(&id);
            live.edges.ready.insert(id, route.clone());
        }
        let geometry = std::sync::Arc::new(live);
        self.buffers.gesture = Some(GestureSnapshot {
            stamp,
            geometry: geometry.clone(),
        });
        Some(geometry)
    }

    fn gesture_layout_geometry<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
    ) -> Option<std::sync::Arc<LiveGeometry>> {
        if self.controller.queries_layout_geometry() {
            self.animated_hit_geometry(source)
        } else {
            None
        }
    }

    /// Evaluates a port against the active wire, using the target's connection validator.
    #[must_use]
    pub fn port_compatibility<T: GraphCommandTarget + ?Sized>(
        &self,
        target: &T,
        port: PortId,
    ) -> Option<bool> {
        if self.document != Some(target.document_key()) {
            return None;
        }
        let validator = |from, to, kind| target.validate_custom_connection(from, to, kind);
        self.controller.port_compatibility(
            target,
            &self.view,
            port,
            &target.policy(),
            Some(&validator),
        )
    }

    #[must_use]
    pub fn reduce_motion(&self) -> bool {
        self.system_reduce_motion || self.host_reduce_motion
    }

    #[must_use]
    pub fn system_reduce_motion(&self) -> bool {
        self.system_reduce_motion
    }

    #[must_use]
    pub fn host_reduce_motion(&self) -> bool {
        self.host_reduce_motion
    }

    pub fn set_host_reduce_motion(&mut self, reduce_motion: bool) {
        self.host_reduce_motion = reduce_motion;
        let effects = self.apply_reduce_motion();
        self.reconcile_without_effects(effects);
    }

    pub fn set_host_reduce_motion_with_effects(&mut self, reduce_motion: bool) -> CanvasEffects {
        self.host_reduce_motion = reduce_motion;
        let effects = self.apply_reduce_motion();
        self.finish_effects(effects)
    }

    #[must_use]
    pub fn effective_motion(&self) -> crate::MotionProfile {
        self.profile().motion.effective(self.reduce_motion())
    }

    fn motion_disabled(&self) -> bool {
        self.is_motion_disabled()
    }

    #[must_use]
    pub fn is_motion_disabled(&self) -> bool {
        self.reduce_motion() || self.profile().motion.is_instant()
    }

    /// Changes defaults for future transitions without restarting current flights.
    pub fn set_motion_profile(&mut self, motion: crate::MotionProfile) {
        self.controller.profile.motion = motion;
        let effects = self.apply_reduce_motion();
        self.reconcile_without_effects(effects);
    }

    /// Changes motion defaults and reports any snap caused by disabling motion.
    pub fn set_motion_profile_with_effects(
        &mut self,
        motion: crate::MotionProfile,
    ) -> CanvasEffects {
        self.controller.profile.motion = motion;
        let effects = self.apply_reduce_motion();
        self.finish_effects(effects)
    }

    fn configure_motion(&mut self) {
        let was_layout_animating = self.is_layout_animating();
        let motion = self.effective_motion();
        self.layout_animator.curve = motion.layout;
        self.preview_animator.curve = motion.preview;
        self.layout_animator.reduce_motion = self.is_motion_disabled();
        self.preview_animator.reduce_motion = self.is_motion_disabled();
        self.optical.configure(motion.optical);
        self.exiting.configure(motion.exit_ghost);
        if self.is_motion_disabled() {
            if was_layout_animating {
                self.hit_stamp = None;
                self.disarm_pointer_fallback();
                self.pending_events
                    .push(crate::CanvasEvent::LayoutAnimationSettled);
                self.mark_redraw();
            }
            self.layout_animator.clear();
            self.preview_animator.clear();
        }
    }

    pub fn set_reduce_motion(&mut self, reduce_motion: bool) {
        self.system_reduce_motion = reduce_motion;
        let effects = self.apply_reduce_motion();
        self.reconcile_without_effects(effects);
    }

    // A subsequent camera move supersedes an immediate settlement before delivery.
    fn reconcile_without_effects(&mut self, mut effects: CanvasEffects) {
        self.reconcile_viewport_motion(&mut effects, false);
        for event in effects.events {
            if let crate::CanvasEvent::ViewportSettled(value) = event {
                self.pending_settled = Some(value)
            } else {
                self.pending_events.push(event)
            }
        }
        if effects.redraw {
            self.invalidate_frame();
        }
    }

    /// Applies the motion preference and reports any camera or layout snap to the host.
    pub fn set_reduce_motion_with_effects(&mut self, reduce_motion: bool) -> CanvasEffects {
        self.system_reduce_motion = reduce_motion;
        let effects = self.apply_reduce_motion();
        self.finish_effects(effects)
    }

    fn apply_reduce_motion(&mut self) -> CanvasEffects {
        let was_active = self.needs_visual_frame();
        let optical = self.optical.active();
        let ghosts = self.exiting.active();
        self.configure_motion();
        let mut effects = CanvasEffects {
            redraw: (optical && !self.optical.active()) || (ghosts && !self.exiting.active()),
            ..Default::default()
        };
        if self.is_motion_disabled() {
            if let Some(destination) = self.animator.target() {
                effects = self.update_viewport(destination, self.motion_origin);
            }
            effects.redraw |= self.animator.cancel() || was_active;
            self.overscroll_return = false;
            self.resume_camera_hover();
        }
        effects
    }

    /// Whether the host should show a keyboard focus ring for the current selection.
    #[must_use]
    pub const fn keyboard_focus_visible(&self) -> bool {
        self.keyboard_focus_visible
    }

    pub fn set_selection<S: GraphSource + ?Sized>(&mut self, source: &S, selection: Selection) {
        self.sync(source);
        self.replace_selection(source, selection);
    }

    fn replace_selection<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        selection: Selection,
    ) -> bool {
        if self.view.selection == selection {
            return false;
        }
        self.hit_stamp = None;
        let scene = self.view.scene_rev();
        *self.view.selection_mut() = selection;
        self.view.prune_structural_selection();
        self.refresh_emphasis(source);
        // A selection-only update changes text ownership under a stationary pointer.
        // Preserve the host's hit only if it was current before the change.
        if let Some(surface) = &mut self.text_surface
            && surface.scene == scene
        {
            surface.scene = self.view.scene_rev();
        }
        self.invalidate_frame();
        true
    }

    /// Replace selection with all visible, selectable nodes, including those off screen.
    pub fn select_all<S: GraphSource + ?Sized>(&mut self, source: &S) -> CanvasEffects {
        self.sync(source);
        let selection = self.selectable_nodes(source, self.view.draw_order().iter().copied());
        self.apply_node_selection(source, selection)
    }

    /// Select a branch root and its visible, selectable descendants.
    pub fn select_subtree<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: NodeId,
    ) -> CanvasEffects {
        self.sync(source);
        let nodes = std::iter::once(root).chain(self.view.descendants(root));
        let selection = self.selectable_nodes(source, nodes);
        self.apply_node_selection(source, selection)
    }

    /// Select visible, selectable members recursively, excluding the container itself.
    pub fn select_container_members<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
    ) -> CanvasEffects {
        self.sync(source);
        let selection = if source.node(container).is_some_and(|node| node.is_container) {
            self.selectable_nodes(source, self.view.container_descendants(container))
        } else {
            Selection::default()
        };
        self.apply_node_selection(source, selection)
    }

    fn selectable_nodes<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        nodes: impl IntoIterator<Item = NodeId>,
    ) -> Selection {
        let policy = source.policy();
        Selection {
            nodes: nodes
                .into_iter()
                .filter(|&id| {
                    self.view.is_node_effectively_visible(id)
                        && source
                            .node(id)
                            .is_some_and(|node| policy.node_selectable(&node))
                })
                .collect(),
            ..Selection::default()
        }
    }

    fn apply_node_selection<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        selection: Selection,
    ) -> CanvasEffects {
        let mut effects = CanvasEffects::default();
        if self.replace_selection(source, selection) {
            self.report_programmatic_selection(&mut effects);
        }
        self.finish_effects(effects)
    }

    fn report_programmatic_selection(&self, effects: &mut CanvasEffects) {
        effects.redraw = true;
        effects.events.push(crate::CanvasEvent::SelectionChanged {
            selection: self.view.selection.clone(),
            origin: crate::ChangeOrigin::Programmatic,
        });
    }

    #[must_use]
    pub fn save_view_state(&self) -> ViewState {
        self.view.save_state()
    }

    /// Legacy snapshots without a source ID are portable. Explicit mismatches leave the engine untouched.
    pub fn try_restore_view_state<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        state: &ViewState,
    ) -> Result<CanvasEffects, ViewStateMismatch> {
        Self::validate_view_state(source, state)?;
        Ok(self.restore_validated_state(source, state.clone()))
    }

    fn validate_view_state<S: GraphSource + ?Sized>(
        source: &S,
        state: &ViewState,
    ) -> Result<(), ViewStateMismatch> {
        let expected = source.source_id();
        if let Some(actual) = state.source_id
            && actual != expected
        {
            return Err(ViewStateMismatch { expected, actual });
        }
        Ok(())
    }

    /// Restores persisted view-local state under the current profile's camera constraints.
    pub fn restore_view_state<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        state: ViewState,
    ) -> CanvasEffects {
        if Self::validate_view_state(source, &state).is_err() {
            return CanvasEffects::default();
        }
        self.restore_validated_state(source, state)
    }

    fn restore_validated_state<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mut state: ViewState,
    ) -> CanvasEffects {
        self.sync(source);
        let before = self.viewport();
        let selection = self.view.selection.clone();
        let focus = self.view.focus_root();
        let mut effects = self.cancel_gesture();
        self.change_editing_node(None, crate::EditEndReason::ViewRestored);
        let had_layout_motion = self.is_layout_animating();
        self.preview_animator.clear();
        self.clear_space_pan();
        self.animator.cancel();
        self.layout_animator.clear();
        if had_layout_motion {
            self.layout_generation = self.layout_generation.wrapping_add(1);
        }
        self.viewport_history.clear();
        self.camera_preview_start = None;
        self.peek_restore = None;
        state.viewport = self
            .camera_settings(self.viewport_size)
            .constrain(state.viewport)
            .unwrap_or(before);
        self.hit_stamp = None;
        self.exiting.clear_ghosts();
        let folds = self.view.effective_folds();
        self.view.restore_state(state, source);
        self.view
            .report_fold_changes(folds, true, &mut effects.events);
        self.refresh_emphasis(source);
        let origin = crate::ChangeOrigin::Programmatic;
        if selection != self.view.selection {
            effects.events.push(crate::CanvasEvent::SelectionChanged {
                selection: self.view.selection.clone(),
                origin,
            });
        }
        if focus != self.view.focus_root() {
            effects.events.push(crate::CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin,
            });
        }
        self.finish_projection(source, Default::default());
        self.prune_transients(source);
        if before != self.viewport() {
            effects.events.push(crate::CanvasEvent::ViewportChanged {
                viewport: self.viewport(),
                origin: crate::ChangeOrigin::Programmatic,
            });
        }
        effects.redraw = true;
        self.finish_effects(effects)
    }

    /// Replaces the selection with one node, or clears it. Programmatic selections may reference
    /// folded nodes; user commands still check effective visibility before editing them.
    pub fn select_node<S: GraphSource + ?Sized>(&mut self, source: &S, node: Option<NodeId>) {
        let mut selection = Selection::default();
        if let Some(node) = node.filter(|&id| source.node(id).is_some()) {
            selection.select_node(node, SelectionMode::Replace);
        }
        self.set_selection(source, selection);
    }

    /// Configure a container after syncing its document. No graph edits or history are created.
    pub fn set_container_hull(
        &mut self,
        container: NodeId,
        options: Option<crate::HullOptions>,
    ) -> bool {
        if !self.view.set_container_hull(container, options) {
            return false;
        }
        self.drop_probe_dirty = true;
        self.invalidate_frame();
        true
    }

    pub fn set_emphasis_mode(&mut self, mode: EmphasisMode) -> bool {
        let changed = self.view.set_emphasis_mode(mode);
        if changed {
            self.request_emphasis();
            self.invalidate_frame();
        }
        changed
    }

    /// Change subtree visibility without reframing the camera.
    pub fn set_focus_root<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: Option<NodeId>,
    ) -> bool {
        let changed = self.project_focus_root(source, root);
        if changed {
            let origin = crate::ChangeOrigin::Programmatic;
            let mut effects = CanvasEffects::default();
            effects.events.push(crate::CanvasEvent::FocusRootChanged {
                root: self.view.focus_root(),
                origin,
            });
            self.reconcile_without_effects(effects);
        }
        changed
    }

    fn center_focus(&mut self, id: NodeId, origin: crate::ChangeOrigin) -> CanvasEffects {
        let Some(target) = self
            .live_node_rect(id)
            .and_then(|rect| rect.center())
            .and_then(|p| self.viewport_centered_on(self.viewport_size, p, self.viewport().zoom))
        else {
            return CanvasEffects::default();
        };
        self.move_viewport(target, Some(self.effective_motion().camera), origin)
    }

    // Reveals and bookmarks supply their own explicit camera transition.
    fn project_focus_root<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: Option<NodeId>,
    ) -> bool {
        self.sync(source);
        let previous = self.snapshot_visible(crate::ExitGhostReason::FocusHoist);
        let changed = self.view.set_focus_root(source, root);
        if changed {
            self.change_editing_node(None, crate::EditEndReason::FocusRootChanged);
            if self.layout_animator.is_active() {
                self.layout_animator.clear();
                self.layout_generation = self.layout_generation.wrapping_add(1);
            }
            self.finish_projection(source, previous);
            self.refresh_emphasis(source);
            self.cancel_gesture();
            self.prune_transients(source);
            self.invalidate_frame();
        }
        changed
    }

    /// Overrides a branch fold in this view and animates newly revealed descendants.
    pub fn set_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        collapsed: Option<bool>,
    ) -> bool {
        self.set_view_collapsed_with_animation(source, node, collapsed, true)
    }

    /// Overrides a branch fold in this view with explicit control over descendant spawn animation.
    ///
    /// Pass `animate = false` when a compaction step will immediately recompute resting positions
    /// before launching spawn animations (via [`Self::spawn_layout_from`]).
    pub fn set_view_collapsed_with_animation<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        collapsed: Option<bool>,
        animate: bool,
    ) -> bool {
        self.sync(source);
        let Some(parent) = source.node(node) else {
            return false;
        };
        let mut descendants = self.view.descendants(node);
        let expanding = self.view.is_collapsed(node) && !collapsed.unwrap_or(parent.collapsed);
        if expanding {
            descendants.retain(|&id| !self.view.is_node_effectively_visible(id));
        }
        let previous = if animate {
            self.snapshot_visible(crate::ExitGhostReason::BranchFold)
        } else {
            Default::default()
        };
        if !self.view.set_view_collapsed(source, node, collapsed) {
            return false;
        }
        self.prune_transients(source);
        if animate {
            self.animate_fold(source, node, expanding, descendants);
        } else {
            for id in descendants {
                self.layout_animator.cancel_node(id);
            }
        }
        self.finish_projection_with_animation(source, previous, animate);
        self.refresh_emphasis(source);
        self.pending_events
            .push(crate::CanvasEvent::NodeFoldToggled {
                node,
                collapsed: self.view.is_collapsed(node),
                view_local: true,
            });
        self.drop_probe_dirty = true;
        self.invalidate_frame();
        true
    }

    pub fn toggle_view_collapsed<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
    ) -> bool {
        self.toggle_view_collapsed_with_animation(source, node, true)
    }

    pub fn toggle_view_collapsed_with_animation<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        animate: bool,
    ) -> bool {
        self.sync(source);
        self.view.next_fold_state(node).is_some_and(|next| {
            self.set_view_collapsed_with_animation(source, node, Some(next), animate)
        })
    }

    /// Animates `revealed` nodes expanding outward from `anchor_node`'s current visual position to
    /// their current resting positions (including any active view layout overrides).
    pub fn spawn_layout_from<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        anchor_node: NodeId,
        revealed: impl IntoIterator<Item = NodeId>,
    ) {
        self.sync(source);
        let Some(parent) = source.node(anchor_node) else {
            return;
        };
        let anchor = self.layout_animator.visual_pos(
            anchor_node,
            self.view
                .view_resting_pos(anchor_node)
                .unwrap_or(parent.pos),
        );
        let targets = revealed
            .into_iter()
            .filter(|&id| self.view.is_node_effectively_visible(id))
            .filter_map(|id| self.view.view_resting_pos(id).map(|pos| (id, pos)));
        self.layout_animator.animate_spawn_from(anchor, targets);
        self.layout_generation = self.layout_generation.wrapping_add(1);
        self.drop_probe_dirty = true;
        self.invalidate_frame();
    }

    fn animate_fold<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        expanding: bool,
        descendants: Vec<NodeId>,
    ) {
        if expanding {
            if let Some(parent) = source.node(node) {
                let anchor = self
                    .layout_animator
                    .visual_pos(node, self.view.view_resting_pos(node).unwrap_or(parent.pos));
                let revealed = descendants
                    .into_iter()
                    .filter(|&id| self.view.is_node_effectively_visible(id))
                    .filter_map(|id| self.view.view_resting_pos(id).map(|pos| (id, pos)));
                self.layout_animator.animate_spawn_from(anchor, revealed);
            }
        } else {
            for id in descendants {
                if !self.view.is_node_effectively_visible(id) {
                    self.layout_animator.cancel_node(id);
                }
            }
        }
    }

    #[must_use]
    pub fn capture_layout_snapshot<S: GraphSource + ?Sized>(&self, source: &S) -> LayoutSnapshot {
        if self.document != Some(source.document_key()) {
            return self.capture_layout_position_snapshot(source);
        }
        let mut positions = self.layout_animator.capture_positions(source);
        self.apply_resting_positions(&mut positions);
        LayoutSnapshot::new(positions, Default::default()).with_document_key(source.document_key())
    }

    #[must_use]
    pub fn capture_layout_position_snapshot<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> LayoutSnapshot {
        if self.document != Some(source.document_key()) {
            let positions = LayoutAnimator::default().capture_positions(source);
            return LayoutSnapshot::new(positions, Default::default())
                .with_document_key(source.document_key());
        }
        let mut positions = self.layout_animator.capture_positions(source);
        self.apply_resting_positions(&mut positions);
        for &id in self.view.draw_order() {
            if let Some(rect) = self.live_node_rect(id)
                && let Some(facts) = source.node(id)
            {
                let rect = if self.view.is_container_collapsed(id) {
                    crate::CanvasRect::new(
                        rect.origin,
                        self.view
                            .expanded_node_rect(id)
                            .map_or(rect.size, |rect| rect.size),
                    )
                } else {
                    rect
                };
                let origin = crate::model::normalized_origin(facts.origin);
                positions.insert(
                    id,
                    CanvasPoint::new(
                        rect.left() + rect.size.width * origin.0,
                        rect.top() + rect.size.height * origin.1,
                    ),
                );
            }
        }
        LayoutSnapshot::new(positions, Default::default()).with_document_key(source.document_key())
    }

    fn apply_resting_positions(&self, positions: &mut FxHashMap<NodeId, CanvasPoint>) {
        for id in self
            .view
            .view_layout_overrides()
            .values()
            .chain(self.view.fold_compaction_overrides().values())
            .flat_map(|m| m.keys())
        {
            if let (Some(pos), Some(rest)) = (positions.get_mut(id), self.drop_probe_pos(*id)) {
                *pos = rest;
            }
        }
    }

    #[must_use]
    pub fn capture_layout_rect_snapshot<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> LayoutSnapshot {
        if self.document != Some(source.document_key()) {
            let mut view = CanvasView::new();
            view.set_default_node_size(self.default_node_size());
            view.set_collapsed_container_sizing(self.profile().scene.collapsed_container_sizing);
            view.sync_graph(source);
            return LayoutAnimator::default().capture_snapshot(source, Some(&view));
        }
        let mut snapshot = self.capture_layout_position_snapshot(source);
        source.for_each_node(&mut |node| {
            if let Some(rect) = self
                .live_node_rect(node.id)
                .or_else(|| self.view.node_rect(source, node.id))
            {
                snapshot.sizes.insert(node.id, rect.size);
                if self.view.is_container_collapsed(node.id) {
                    snapshot.collapsed_containers.insert(node.id);
                }
            }
        });
        snapshot
    }

    pub fn animate_layout_from<
        S: GraphSource + ?Sized,
        B: crate::animation::LayoutPositionSource + ?Sized,
    >(
        &mut self,
        before: &B,
        source: &S,
    ) -> bool {
        if before
            .document_key()
            .is_some_and(|document| document != source.document_key())
        {
            return false;
        }
        self.sync(source);
        let (active, changed) = self.animate_synced_positions(before.positions());
        if changed {
            self.layout_generation = self.layout_generation.wrapping_add(1);
        }
        self.invalidate_frame();
        active
    }

    fn animate_synced_positions(
        &mut self,
        positions: &FxHashMap<NodeId, CanvasPoint>,
    ) -> (bool, bool) {
        let mut active = false;
        let mut changed = false;
        for (&id, &from) in positions {
            if let Some(to) = self.view.view_resting_pos(id) {
                let had = self.layout_animator.has_pos_override(id);
                let started = self.layout_animator.animate_node(id, from, to);
                active |= started;
                changed |= started || (had && !self.layout_animator.has_pos_override(id));
            }
        }
        (active, changed)
    }

    pub fn animate_layout_from_rect_snapshot<S: GraphSource + ?Sized>(
        &mut self,
        before: &LayoutSnapshot,
        source: &S,
    ) -> bool {
        if before
            .document_key()
            .is_some_and(|document| document != source.document_key())
        {
            return false;
        }
        self.sync(source);
        let active = self.animate_synced_rects(before, source);
        self.invalidate_frame();
        active
    }

    fn animate_synced_rects<S: GraphSource + ?Sized>(
        &mut self,
        before: &LayoutSnapshot,
        source: &S,
    ) -> bool {
        let (mut active, mut changed) = self.animate_synced_positions(&before.positions);
        for (&id, &from) in &before.sizes {
            if let Some(to) = self.view.node_rect(source, id).map(|rect| rect.size) {
                let had = self.layout_animator.has_size_override(id);
                let started = if before.collapsed_containers.contains(&id)
                    != self.view.is_container_collapsed(id)
                {
                    self.layout_animator.animate_fold_size(
                        id,
                        from,
                        to,
                        self.effective_motion().container_fold,
                    )
                } else {
                    self.layout_animator.animate_size(id, from, to)
                };
                active |= started;
                changed |= started || (had && !self.layout_animator.has_size_override(id));
            }
        }
        if changed {
            self.layout_generation = self.layout_generation.wrapping_add(1);
        }
        active
    }
}

#[test]
fn sequence_exhaustion_retires_the_pane() {
    let mut p = PendingFrame::default();
    let old = p.begin();
    p.1.seq = u64::MAX;
    let new = p.begin();
    assert_ne!(new.pane, old.pane);
    assert_eq!(new.seq, 1);
    assert_ne!(new, MountToken::default());
    assert!(p.clone().0.is_none());
}

#[test]
fn bump_settle_generation_wraps_without_overflow() {
    let mut engine = CanvasEngine {
        settle_generation: u64::MAX,
        ..Default::default()
    };
    engine.bump_settle_generation();
    assert_eq!(engine.settle_generation, 0);
}
