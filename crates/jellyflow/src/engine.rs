//! Canvas interaction, scene, camera, and command orchestration.

mod camera;
mod clicks;
mod commands;
mod dispatch;
mod frame;
mod overrides;
mod pointer;

use rustc_hash::FxHashMap;

use crate::interaction::CanvasController;
use crate::view::LiveGeometry;
use crate::{
    CanvasEffects, CanvasPoint, CanvasProfile, CanvasView, EmphasisMode, GraphCommandTarget,
    GraphId, GraphPolicy, GraphRevisions, GraphSource, HitPlan, InteractionPresentation,
    LayoutAnimator, LayoutSnapshot, MiniMapProjection, NodeId, NodeLod, PointerButton,
    PointerSample, PortId, SceneSettings, Selection, SelectionMode, ToolMode, ViewRect, ViewSize,
    ViewState, ViewportAnimator, ViewportHistory,
};

use self::clicks::ClickTracker;
use self::frame::OverlayRegistration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CameraGestureOwner {
    Canvas,
    Blocked,
}

#[derive(Debug, Clone, Copy)]
enum HeldPointer {
    Gesture(PointerButton),
    Adornment {
        node: NodeId,
        slot: u32,
        rect: ViewRect,
    },
    RightClickOrPan(PointerSample),
    Click {
        part: crate::CanvasPart,
        start: crate::ViewPoint,
        mode: SelectionMode,
    },
    Branch {
        child: NodeId,
        start: crate::ViewPoint,
        can_reparent: bool,
        mode: SelectionMode,
    },
    MiniMap(MiniMapProjection),
}

impl HeldPointer {
    fn button(self) -> PointerButton {
        match self {
            Self::Gesture(button) => button,
            Self::RightClickOrPan(_) => PointerButton::Right,
            Self::Adornment { .. }
            | Self::Branch { .. }
            | Self::Click { .. }
            | Self::MiniMap(_) => PointerButton::Left,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct DocumentStamp {
    key: crate::DocumentKey,
    revisions: Option<GraphRevisions>,
}

impl DocumentStamp {
    fn from_source<S: GraphSource + ?Sized>(source: &S) -> Self {
        Self {
            key: source.document_key(),
            revisions: source.revisions(),
        }
    }

    fn spatial_key(self) -> (crate::DocumentKey, Option<(u64, u64)>) {
        (
            self.key,
            self.revisions.map(|rev| (rev.topology, rev.geometry)),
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
struct FrameHitStamp {
    document: Option<crate::DocumentKey>,
    revisions: Option<GraphRevisions>,
    scene: u64,
    viewport: crate::ViewportTransform,
    size: ViewSize,
    editing_node: Option<NodeId>,
    presentation_active: bool,
}

#[derive(Debug, Clone, Copy)]
struct TextSurface {
    hit: crate::HitTarget,
    modifiers: crate::ModifiersState,
    context: crate::InputContext,
    scene: u64,
    viewport: crate::ViewportTransform,
}

// An engine clone cannot finish the original engine's mount.
#[derive(Debug, Default)]
struct PendingFrame(Option<std::sync::Arc<()>>);

impl Clone for PendingFrame {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// A renderer-neutral canvas. Adapters supply native samples and measurements, then carry out
/// returned effects; only this engine decides gesture ownership and when to submit a command.
#[derive(Debug, Clone)]
pub struct CanvasEngine {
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
    space_held: bool,
    edit: Option<EditState>,
    clicks: ClickTracker,
    // The coarse tracker handles timing and thresholds. These parts also require exact identity.
    last_click_part: Option<crate::CanvasPart>,
    animator: ViewportAnimator,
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
    pending_frame: PendingFrame,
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
    occluders: Vec<ViewRect>,
    minimap_override: Option<Option<ViewRect>>,
    minimap_padding_px: f32,
}

impl Default for CanvasEngine {
    fn default() -> Self {
        Self::new(CanvasProfile::default())
    }
}

impl CanvasEngine {
    #[must_use]
    pub fn new(profile: CanvasProfile) -> Self {
        let mut view = CanvasView::new();
        view.detach_structural_edges = profile.gestures.structural_edge_delete_detaches_branch;
        view.configure_connectors(
            profile.scene.structural_connectors,
            profile.drop.orientation,
        );
        view.viewport = profile
            .camera
            .constrain(view.viewport)
            .unwrap_or(view.viewport);
        view.set_parallel_edge_spacing(profile.scene.parallel_edge_spacing);
        view.set_min_node_hit_size(profile.scene.min_node_hit_size_px);
        view.set_min_measured_port_hit_size(profile.scene.min_measured_port_hit_size_px);
        Self {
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
            space_held: false,
            edit: None,
            clicks: ClickTracker::default(),
            last_click_part: None,
            animator: ViewportAnimator::default(),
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
            pending_frame: PendingFrame::default(),
            hit_plan: None,
            overlays: Vec::new(),
            saved_hits: Default::default(),
            hit_stamp: None,
            last_frame_rev: None,
            text_surface: None,
            last_lod: None,
            camera_owners: FxHashMap::default(),
            occluder_rev: 0,
            occluders: Vec::new(),
            minimap_override: None,
            minimap_padding_px: 8.0,
        }
    }

    #[must_use]
    pub const fn view(&self) -> &CanvasView {
        &self.view
    }

    #[must_use]
    pub const fn profile(&self) -> &CanvasProfile {
        &self.controller.profile
    }

    /// Updates scene and hit settings while keeping the active gesture and animation.
    pub fn set_scene_settings(&mut self, scene: SceneSettings) {
        if self.controller.profile.scene != scene {
            self.controller.profile.scene = scene;
            self.view.clear_drop_labels();
            self.hit_stamp = None;
            self.view.set_min_node_hit_size(scene.min_node_hit_size_px);
            self.view.configure_connectors(
                scene.structural_connectors,
                self.controller.profile.drop.orientation,
            );
            self.view
                .set_parallel_edge_spacing(scene.parallel_edge_spacing);
            self.view
                .set_min_measured_port_hit_size(scene.min_measured_port_hit_size_px);
            self.invalidate_frame();
        }
    }

    /// Switches the active branch layout orientation (`Bilateral`, `Right`, `TopDown`,
    /// `IndentOutline`, `Radial`, etc.) and updates derived structural connectors in place without
    /// cancelling active animations.
    pub fn set_branch_layout_mode(&mut self, orientation: crate::BranchLayoutMode) {
        if self.controller.profile.drop.orientation != orientation {
            self.controller.profile.drop.orientation = orientation;
            self.view.clear_drop_labels();
            self.hit_stamp = None;
            self.view.configure_connectors(
                self.controller.profile.scene.structural_connectors,
                orientation,
            );
            self.invalidate_frame();
        }
    }

    /// Rebuild transient scene and gesture state for a new profile. The next sync
    /// rebuilds geometry using the retained document-local view state.
    pub fn reset_profile_preserving_view(&mut self, profile: CanvasProfile) {
        let mut fresh = Self::new(profile);
        fresh.document = self.document;
        fresh.viewport_size = self.viewport_size;
        fresh.frame_rev = self.frame_rev;
        fresh.occluder_rev = self.occluder_rev.wrapping_add(1);
        fresh.controller.tool_mode = self.tool_mode();
        fresh.view.inherit_state(&mut self.view);
        fresh.view.viewport = profile
            .camera
            .constrain(self.viewport())
            .unwrap_or(fresh.viewport());
        *self = fresh;
    }

    pub fn set_profile(&mut self, profile: CanvasProfile) -> CanvasEffects {
        let mut effects = self.cancel_gesture();
        self.space_held = false;
        self.hit_stamp = None;
        self.controller.profile = profile;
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
            .set_min_measured_port_hit_size(profile.scene.min_measured_port_hit_size_px);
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

    #[must_use]
    pub fn captured_button(&self) -> Option<PointerButton> {
        self.pointer.map(HeldPointer::button)
    }

    /// Whether a pointer is captured or a controller gesture is in progress.
    #[must_use]
    pub fn has_active_gesture(&self) -> bool {
        self.captured_button().is_some() || !self.controller.is_idle()
    }

    fn auto_pan_active(&self, sample: PointerSample, panel: Option<ViewRect>) -> bool {
        !self.awaiting_drop_label_publish
            && self.controller.auto_pan_active(&self.view, sample)
            && !self.pointer_occluded(sample.view_pos, sample.viewport_size, panel)
    }

    #[must_use]
    pub fn needs_tick(&self) -> bool {
        self.animator.is_active()
            || self.layout_animator.is_active()
            || self.preview_animator.is_active()
            || self
                .last_sample
                .is_some_and(|(sample, panel)| self.auto_pan_active(sample, panel))
    }

    /// `true` while the camera is actively panning, minimap-dragging, edge auto-panning, or
    /// running a [`ViewportAnimator`] transition.
    #[must_use]
    pub fn is_viewport_moving(&self) -> bool {
        self.animator.is_active()
            || self.controller.is_panning()
            || matches!(self.pointer, Some(HeldPointer::MiniMap(_)))
            || self
                .last_sample
                .is_some_and(|(sample, panel)| self.auto_pan_active(sample, panel))
    }

    /// `true` while [`LayoutAnimator`] is interpolating node positions or container sizes.
    #[must_use]
    pub fn is_layout_animating(&self) -> bool {
        self.layout_animator.is_active() || self.preview_animator.is_active()
    }

    /// Resolves the active semantic level-of-detail tier from the current zoom and scene profile.
    #[must_use]
    pub fn lod(&self) -> NodeLod {
        self.layout_options(self.viewport_size)
            .resolve_lod(self.view.viewport.zoom)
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

    /// Called by the host only once an editor actually mounts, or to signal that it closed.
    pub fn set_editing_node(&mut self, node: Option<NodeId>) {
        let next = node
            .filter(|&id| self.view.is_node_effectively_visible(id))
            .map(|node| EditState {
                node,
                focus_root: self.view.focus_root(),
                collapsed: self.view.is_collapsed(node),
            });
        if self.edit != next {
            self.edit = next;
            self.clicks.clear();
            self.hit_stamp = None;
            self.invalidate_frame();
        }
    }

    /// Synchronizes the view; changing document invalidates all document-bound transient state.
    /// The next dispatch releases any previously requested native capture.
    pub fn sync<S: GraphSource + ?Sized>(&mut self, source: &S) {
        let stamp = DocumentStamp::from_source(source);
        if self.document != Some(stamp.key) {
            self.spatial_stamp = None;
            self.cancel_gesture();
            self.controller.on_pointer_leave();
            self.animator.cancel();
            self.layout_animator.clear();
            self.preview_animator.clear();
            self.viewport_history.clear();
            self.camera_preview_start = None;
            self.peek_restore = None;
            self.edit = None;
            self.space_held = false;
            self.overlays.clear();
            self.hit_stamp = None;
            self.text_surface = None;
            self.last_lod = None;
            if self.document.is_some() {
                self.view.clear_node_lod_overrides();
            }
            self.document = Some(stamp.key);
        }
        if self.synced_revisions != stamp.revisions
            && matches!(
                self.pointer,
                Some(HeldPointer::Click {
                    part: crate::CanvasPart::EdgeLabel { .. },
                    ..
                })
            )
        {
            // A label slot can be reused by a different label after an edit.
            self.cancel_gesture();
        }
        let before = self.view.scene_rev();
        let policy = source.policy();
        // An unversioned sync closes publication. Keep the last snapshot readable
        // until the full spatial diff or the host invalidates its geometry.
        if stamp.revisions.is_none() {
            self.last_frame_rev = None;
        }
        if self.graph_policy != Some(policy) || self.synced_revisions != stamp.revisions {
            self.invalidate_native_hits();
        }
        if policy.is_read_only() && self.controller.has_document_gesture() {
            self.cancel_gesture();
        }
        if self.spatial_stamp != Some(stamp.spatial_key()) || stamp.revisions.is_none() {
            self.prune_layout_roots(source);
        }
        self.view.sync_graph(source);
        if self.view.scene_rev() != before || self.spatial_stamp != Some(stamp.spatial_key()) {
            self.text_surface = None;
        }
        if self.probed_labels != self.view.label_generation {
            self.probed_labels = self.view.label_generation;
            if self.controller.has_drop_preview() {
                self.drop_probe_dirty = true;
            }
        }
        if self.spatial_stamp != Some(stamp.spatial_key())
            || self.view.scene_rev() != before
            || self.synced_revisions != stamp.revisions
            || self.graph_policy != Some(policy)
            || self.drop_probe_dirty
        {
            self.refresh_drop_preview(source);
            self.invalidate_frame();
        }
        self.graph_policy = Some(policy);
        self.spatial_stamp = Some(stamp.spatial_key());
        self.synced_revisions = stamp.revisions;
        self.prune_transients(source);
    }

    fn prune_transients<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.layout_animator.prune_missing(source);
        self.preview_animator.prune_missing(source);
        self.controller.prune_hover(source, &self.view);
        if let Some(HeldPointer::Adornment { node, .. }) = self.pointer
            && !self.view.is_node_effectively_visible(node)
        {
            self.cancel_gesture();
        }
        self.edit = self.edit.and_then(|edit| {
            let collapsed = self.view.is_collapsed(edit.node);
            (self.view.is_node_effectively_visible(edit.node)
                && self.view.focus_root() == edit.focus_root
                && (!collapsed || edit.collapsed))
                .then_some(EditState { collapsed, ..edit })
        });
    }

    /// Expire host regions and label drop targets together. For unversioned
    /// sources, call this after native content changes that leave geometry intact.
    pub fn invalidate_native_hits(&mut self) {
        self.view.clear_drop_labels();
        self.hit_stamp = None;
        self.hit_plan = None;
        self.last_frame_rev = None;
        self.saved_hits = Default::default();
    }

    fn invalidate_frame(&mut self) {
        if self.text_surface.is_some_and(|surface| {
            surface.scene != self.view.scene_rev() || surface.viewport != self.viewport()
        }) {
            self.text_surface = None;
        }
        self.frame_rev = self.frame_rev.wrapping_add(1);
        self.pending_frame.0 = None;
        self.last_frame_rev = None;
        if let Some(plan) = self.hit_plan.take() {
            self.saved_hits = plan.hits;
        }
        if self
            .hit_stamp
            .is_some_and(|stamp| stamp.presentation_active)
        {
            self.hit_stamp = None;
        }
    }

    fn set_viewport_size(&mut self, size: ViewSize) {
        if size.is_positive_finite() && size != self.viewport_size {
            self.text_surface = None;
            self.viewport_size = size;
            self.view.clear_drop_labels();
            self.invalidate_frame();
        }
    }

    #[must_use]
    pub fn presentation<S: GraphSource + ?Sized>(&self, source: &S) -> InteractionPresentation {
        if self.document != Some(source.document_key()) {
            return InteractionPresentation::default();
        }
        let mut presentation = self.controller.presentation(source, &self.view);
        presentation.gesture_active |= self.pointer.is_some();
        if let Some(HeldPointer::Branch {
            child,
            start,
            can_reparent: true,
            ..
        }) = self.pointer
            && let Some((sample, _)) = self.last_sample
            && start.distance_to(sample.view_pos)
                >= self.profile().gestures.connection_drag_threshold_px
            && let Some(pos) = sample.view_pos.to_canvas_point(self.viewport())
        {
            presentation.branch_reconnect = Some((child, pos));
        }
        presentation.is_viewport_moving = self.is_viewport_moving();
        presentation.is_layout_animating = self.is_layout_animating();
        if self.is_layout_animating() || !self.view.drag_preview_overrides.is_empty() {
            for (id, pos) in self.preview_animator.visual_overrides() {
                presentation.node_visual_overrides.entry(id).or_insert(pos);
            }
            for (&id, &pos) in &self.view.drag_preview_overrides {
                presentation.node_visual_overrides.entry(id).or_insert(pos);
            }
            self.add_layout_overrides(&mut presentation);
            self.controller
                .refresh_connection_preview(source, &self.view, &mut presentation);
        }
        presentation
    }

    fn add_layout_overrides(&self, presentation: &mut InteractionPresentation) {
        for (id, pos) in self
            .layout_animator
            .visual_overrides_excluding(crate::AnimationSource::DragPreview)
        {
            presentation.node_visual_overrides.entry(id).or_insert(pos);
        }
        for (id, size) in self.layout_animator.size_overrides() {
            presentation.node_size_overrides.entry(id).or_insert(size);
        }
    }

    fn animated_hit_geometry<S: GraphSource + ?Sized>(&self, source: &S) -> Option<LiveGeometry> {
        if !self.layout_animator.is_active() {
            return None;
        }
        let mut presentation = InteractionPresentation::default();
        self.add_layout_overrides(&mut presentation);
        Some(self.view.live_geometry(source, &presentation))
    }

    fn gesture_layout_geometry<S: GraphSource + ?Sized>(&self, source: &S) -> Option<LiveGeometry> {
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
        self.layout_animator.reduce_motion
    }

    pub fn set_reduce_motion(&mut self, reduce_motion: bool) {
        if self.apply_reduce_motion(reduce_motion).redraw {
            self.invalidate_frame();
        }
    }

    /// Applies the motion preference and reports any camera or layout snap to the host.
    pub fn set_reduce_motion_with_effects(&mut self, reduce_motion: bool) -> CanvasEffects {
        let effects = self.apply_reduce_motion(reduce_motion);
        self.finish_effects(effects)
    }

    fn apply_reduce_motion(&mut self, reduce_motion: bool) -> CanvasEffects {
        self.layout_animator.reduce_motion = reduce_motion;
        self.preview_animator.reduce_motion = reduce_motion;
        let mut effects = CanvasEffects::default();
        if reduce_motion {
            if let Some(destination) = self.animator.target() {
                effects = self.update_viewport(destination, self.motion_origin);
            }
            effects.redraw |= self.animator.cancel()
                || self.layout_animator.is_active()
                || self.preview_animator.is_active();
            self.layout_animator.clear();
            self.preview_animator.clear();
        }
        effects
    }

    pub fn set_selection<S: GraphSource + ?Sized>(&mut self, source: &S, selection: Selection) {
        self.sync(source);
        if self.view.selection != selection {
            self.hit_stamp = None;
        }
        self.view.selection = selection;
        self.view.prune_structural_selection();
        self.invalidate_frame();
    }

    /// Restores persisted view-local state under the current profile's camera constraints.
    pub fn restore_view_state<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mut state: ViewState,
    ) -> CanvasEffects {
        self.sync(source);
        let before = self.viewport();
        let mut effects = self.cancel_gesture();
        self.edit = None;
        self.space_held = false;
        self.animator.cancel();
        self.layout_animator.clear();
        self.viewport_history.clear();
        self.camera_preview_start = None;
        self.peek_restore = None;
        state.viewport = self
            .profile()
            .camera
            .constrain(state.viewport)
            .unwrap_or(before);
        self.hit_stamp = None;
        self.view.restore_state(state, source);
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
            self.invalidate_frame();
        }
        changed
    }

    pub fn set_focus_root<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: Option<NodeId>,
    ) -> bool {
        self.sync(source);
        let changed = self.view.set_focus_root(source, root);
        if changed {
            self.edit = None;
            self.layout_animator.clear();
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
    pub fn capture_layout_snapshot<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> FxHashMap<NodeId, CanvasPoint> {
        if self.document != Some(source.document_key()) {
            return LayoutAnimator::default().capture_positions(source);
        }
        let mut positions = self.layout_animator.capture_positions(source);
        self.apply_resting_positions(&mut positions);
        positions
    }

    fn apply_resting_positions(&self, positions: &mut FxHashMap<NodeId, CanvasPoint>) {
        for id in self
            .view
            .view_layout_overrides()
            .values()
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
            return LayoutAnimator::default().capture_snapshot(source, None);
        }
        let mut snapshot = self
            .layout_animator
            .capture_snapshot(source, Some(&self.view));
        self.apply_resting_positions(&mut snapshot.positions);
        snapshot
    }

    pub fn animate_layout_from<S: GraphSource + ?Sized>(
        &mut self,
        before: &FxHashMap<NodeId, CanvasPoint>,
        source: &S,
    ) -> bool {
        self.sync(source);
        let mut active = false;
        for (&id, &from) in before {
            if let Some(to) = self.view.view_resting_pos(id) {
                active |= self.layout_animator.animate_node(id, from, to);
            }
        }
        if active {
            self.layout_generation = self.layout_generation.wrapping_add(1);
        }
        self.invalidate_frame();
        active
    }

    pub fn animate_layout_from_rect_snapshot<S: GraphSource + ?Sized>(
        &mut self,
        before: &LayoutSnapshot,
        source: &S,
    ) -> bool {
        let mut active = self.animate_layout_from(&before.positions, source);
        for (&id, &from) in &before.sizes {
            if let Some(to) = source.node(id).and_then(|node| node.sizing.explicit_size()) {
                active |= self.layout_animator.animate_size(id, from, to);
            }
        }
        if active {
            self.layout_generation = self.layout_generation.wrapping_add(1);
        }
        self.invalidate_frame();
        active
    }
}
