use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::geometry::{
    CanvasPoint, CanvasRect, ViewDelta, ViewInsets, ViewPoint, ViewRect, ViewSize,
};
use crate::ids::{GraphId, NodeId};
use crate::{GraphSource, NodeLod, Selection};

pub const DEFAULT_VIEWPORT_SETTLE_DELAY_SECS: f32 = 0.15;

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ViewportSettled {
    pub viewport: ViewportTransform,
    pub viewport_size: ViewSize,
    pub lod: NodeLod,
}

impl ViewportSettled {
    #[must_use]
    pub const fn new(viewport: ViewportTransform, viewport_size: ViewSize, lod: NodeLod) -> Self {
        Self {
            viewport,
            viewport_size,
            lod,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub enum ViewportSettleAction {
    #[default]
    None,
    /// Replace the host's outstanding one-shot timer with this delay.
    ScheduleAfterSecs(f32),
    Settled(ViewportSettled),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SettleState {
    Idle,
    Moving,
    Pending,
}

/// Tracks the last observed camera and viewport extent without requesting frame ticks.
/// Call reconcile after input, layout and programmatic changes. Cancel the host timer
/// whenever is_pending becomes false.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewportSettleTracker {
    delay_secs: f32,
    last: Option<(ViewportTransform, ViewSize)>,
    state: SettleState,
    settled_zoom: f32,
    motion_kind: ViewportMotionKind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ViewportMotionKind {
    #[default]
    Idle,
    Panning,
    Zooming,
}

impl Default for ViewportSettleTracker {
    fn default() -> Self {
        Self::new(DEFAULT_VIEWPORT_SETTLE_DELAY_SECS)
    }
}

impl ViewportSettleTracker {
    #[must_use]
    pub fn new(delay_secs: f32) -> Self {
        let mut tracker = Self {
            delay_secs: 0.0,
            last: None,
            state: SettleState::Idle,
            settled_zoom: 1.0,
            motion_kind: ViewportMotionKind::Idle,
        };
        tracker.set_delay_secs(delay_secs);
        tracker
    }

    #[must_use]
    pub const fn delay_secs(&self) -> f32 {
        self.delay_secs
    }

    pub fn set_delay_secs(&mut self, delay_secs: f32) {
        self.delay_secs = if delay_secs.is_finite() {
            delay_secs.max(0.0)
        } else {
            0.0
        };
    }

    pub fn reset(&mut self, viewport: ViewportTransform, size: ViewSize) {
        self.last = Some((viewport, size));
        self.state = SettleState::Idle;
        self.settled_zoom = zoom_or_one(viewport.zoom);
        self.motion_kind = ViewportMotionKind::Idle;
    }

    #[must_use]
    pub const fn viewport_motion_kind(&self) -> ViewportMotionKind {
        self.motion_kind
    }

    #[must_use]
    pub const fn settled_zoom(&self) -> f32 {
        self.settled_zoom
    }

    pub(crate) fn mark_motion(&mut self, kind: ViewportMotionKind) {
        if kind == ViewportMotionKind::Zooming
            || self.motion_kind != ViewportMotionKind::Zooming && kind != ViewportMotionKind::Idle
        {
            self.motion_kind = kind;
        }
    }

    #[must_use]
    pub const fn is_pending(&self) -> bool {
        matches!(self.state, SettleState::Pending)
    }

    /// The first observation establishes the baseline. Resizes and bursts of input
    /// debounce, while a completed animation can settle on its final frame.
    #[must_use]
    pub fn reconcile(
        &mut self,
        viewport: ViewportTransform,
        size: ViewSize,
        lod: NodeLod,
        is_engine_moving: bool,
        debounce_input: bool,
    ) -> ViewportSettleAction {
        let last = self.last.replace((viewport, size));
        if let Some((previous, _)) = last {
            if previous.zoom != viewport.zoom {
                self.mark_motion(ViewportMotionKind::Zooming);
            } else if previous.pan != viewport.pan {
                self.mark_motion(ViewportMotionKind::Panning);
            }
        } else {
            self.settled_zoom = zoom_or_one(viewport.zoom);
        }
        if is_engine_moving {
            self.mark_motion(ViewportMotionKind::Panning);
            self.state = SettleState::Moving;
            return ViewportSettleAction::None;
        }
        let ended = self.state == SettleState::Moving;
        let resized = last.is_some_and(|(_, prev)| {
            prev.is_positive_finite() && size.is_positive_finite() && prev != size
        });
        let changed = resized || last.is_some_and(|(prev, _)| prev != viewport);
        if !ended && !changed && !(self.is_pending() && self.delay_secs == 0.0) {
            return ViewportSettleAction::None;
        }
        if (debounce_input || (resized && !ended)) && self.delay_secs > 0.0 {
            self.state = SettleState::Pending;
            return ViewportSettleAction::ScheduleAfterSecs(self.delay_secs);
        }
        self.state = SettleState::Idle;
        self.settled_zoom = zoom_or_one(viewport.zoom);
        self.motion_kind = ViewportMotionKind::Idle;
        ViewportSettleAction::Settled(ViewportSettled::new(viewport, size, lod))
    }

    /// Deliver only the latest scheduled timer. A resumed motion supersedes it.
    #[must_use]
    pub fn on_timer_elapsed(
        &mut self,
        viewport: ViewportTransform,
        size: ViewSize,
        lod: NodeLod,
        is_engine_moving: bool,
    ) -> Option<ViewportSettled> {
        if !self.is_pending() {
            return None;
        }
        if is_engine_moving {
            self.state = SettleState::Moving;
            return None;
        }
        self.reset(viewport, size);
        Some(ViewportSettled::new(viewport, size, lod))
    }
}

fn zoom_or_one(zoom: f32) -> f32 {
    if valid_zoom(zoom) { zoom } else { 1.0 }
}

/// Rounds to the nearest positive multiple of a zoom step.
/// Invalid zooms use 1.0 and invalid steps leave the resolved zoom unchanged.
#[must_use]
pub fn quantize_zoom_step(zoom: f32, step: f32) -> f32 {
    let zoom = zoom_or_one(zoom);
    if !step.is_finite() || step <= 0.0 {
        return zoom;
    }
    let quantized = (f64::from(zoom) / f64::from(step)).round().max(1.0) * f64::from(step);
    let quantized = quantized as f32;
    if quantized.is_finite() && quantized > 0.0 {
        quantized
    } else {
        zoom
    }
}

/// Returns the nearest finite positive level. Ties favor the smaller level.
/// If no level is usable, returns the input zoom when valid or 1.0 otherwise.
#[must_use]
pub fn quantize_zoom_levels(zoom: f32, levels: &[f32]) -> f32 {
    let zoom = zoom_or_one(zoom);
    levels
        .iter()
        .copied()
        .filter(|level| level.is_finite() && *level > 0.0)
        .min_by(|left, right| {
            (f64::from(*left) - f64::from(zoom))
                .abs()
                .total_cmp(&(f64::from(*right) - f64::from(zoom)).abs())
                .then_with(|| left.total_cmp(right))
        })
        .unwrap_or(zoom)
}

/// Relative position within the usable viewport, measured from its top left.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewportAnchor {
    pub x: f32,
    pub y: f32,
}

impl Default for ViewportAnchor {
    fn default() -> Self {
        Self::CENTER
    }
}

impl ViewportAnchor {
    pub const CENTER: Self = Self { x: 0.5, y: 0.5 };
    pub const LEFT_THIRD: Self = Self { x: 0.25, y: 0.5 };
    pub const TOP_THIRD: Self = Self { x: 0.5, y: 0.33 };

    #[must_use]
    pub fn new(x: f32, y: f32) -> Self {
        let factor = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.5
            }
        };
        Self {
            x: factor(x),
            y: factor(y),
        }
    }

    #[must_use]
    pub fn resolve_in(self, rect: ViewRect) -> Option<ViewPoint> {
        if !rect.is_positive_finite() {
            return None;
        }
        let Self { x, y } = Self::new(self.x, self.y);
        Some(ViewPoint::new(
            rect.origin.x + rect.size.width * x,
            rect.origin.y + rect.size.height * y,
        ))
    }
}

/// Options for framing one node. Unspecified zoom and insets inherit camera settings.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct FocusOptions {
    pub min_zoom: Option<f32>,
    pub viewport_anchor: ViewportAnchor,
    pub insets: Option<ViewInsets>,
    pub allow_unfold: bool,
    pub allow_exit_focus_root: bool,
    pub select: bool,
    pub transition: Option<ViewportTransition>,
}

impl Default for FocusOptions {
    fn default() -> Self {
        Self {
            min_zoom: None,
            viewport_anchor: ViewportAnchor::CENTER,
            insets: None,
            allow_unfold: true,
            allow_exit_focus_root: true,
            select: false,
            transition: None,
        }
    }
}

impl FocusOptions {
    #[must_use]
    pub fn with_min_zoom(mut self, min_zoom: impl Into<Option<f32>>) -> Self {
        self.min_zoom = min_zoom.into();
        self
    }

    #[must_use]
    pub const fn with_viewport_anchor(mut self, viewport_anchor: ViewportAnchor) -> Self {
        self.viewport_anchor = viewport_anchor;
        self
    }

    #[must_use]
    pub fn with_insets(mut self, insets: impl Into<Option<ViewInsets>>) -> Self {
        self.insets = insets.into();
        self
    }

    #[must_use]
    pub const fn with_allow_unfold(mut self, allow_unfold: bool) -> Self {
        self.allow_unfold = allow_unfold;
        self
    }

    #[must_use]
    pub const fn with_allow_exit_focus_root(mut self, allow_exit_focus_root: bool) -> Self {
        self.allow_exit_focus_root = allow_exit_focus_root;
        self
    }

    #[must_use]
    pub const fn with_select(mut self, select: bool) -> Self {
        self.select = select;
        self
    }

    #[must_use]
    pub fn with_transition(mut self, transition: impl Into<Option<ViewportTransition>>) -> Self {
        self.transition = transition.into();
        self
    }
}

/// Geometry to bring into the visible part of a canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum RevealTarget {
    Node(NodeId),
    /// The root and visible branch descendants. Depth zero includes only the root.
    BranchSubtree {
        root: NodeId,
        max_depth: Option<usize>,
    },
    CanvasRect(CanvasRect),
    NodeSubRect {
        node: NodeId,
        /// Canvas units relative to the top-left of the card.
        local_rect: CanvasRect,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub enum RevealZoomPolicy {
    #[default]
    Preserve,
    MinZoom(f32),
    FitIfOversized,
}

/// Geometry used when planning a reveal during an interaction or layout transition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RevealGeometrySource {
    #[default]
    Resting,
    Presented,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct RevealOptions {
    /// Place the target center at this anchor within the chosen unoccluded area.
    pub viewport_anchor: Option<ViewportAnchor>,
    pub geometry_source: RevealGeometrySource,
    pub margin_px: f32,
    pub insets: Option<ViewInsets>,
    pub zoom_policy: RevealZoomPolicy,
    pub allow_unfold: bool,
    pub allow_exit_focus_root: bool,
    pub respect_occluders: bool,
    pub restore_selection: bool,
}

impl Default for RevealOptions {
    fn default() -> Self {
        Self {
            viewport_anchor: None,
            geometry_source: RevealGeometrySource::Resting,
            margin_px: 24.0,
            insets: None,
            zoom_policy: RevealZoomPolicy::Preserve,
            allow_unfold: true,
            allow_exit_focus_root: false,
            respect_occluders: true,
            restore_selection: false,
        }
    }
}

impl RevealOptions {
    #[must_use]
    pub const fn with_viewport_anchor(mut self, anchor: ViewportAnchor) -> Self {
        self.viewport_anchor = Some(anchor);
        self
    }

    #[must_use]
    pub const fn with_geometry_source(mut self, source: RevealGeometrySource) -> Self {
        self.geometry_source = source;
        self
    }
    #[must_use]
    pub const fn with_restore_selection(mut self, restore: bool) -> Self {
        self.restore_selection = restore;
        self
    }

    #[must_use]
    pub const fn with_margin_px(mut self, margin_px: f32) -> Self {
        self.margin_px = margin_px;
        self
    }

    #[must_use]
    pub fn with_insets(mut self, insets: impl Into<Option<ViewInsets>>) -> Self {
        self.insets = insets.into();
        self
    }

    #[must_use]
    pub const fn with_zoom_policy(mut self, policy: RevealZoomPolicy) -> Self {
        self.zoom_policy = policy;
        self
    }

    #[must_use]
    pub const fn with_allow_unfold(mut self, allow: bool) -> Self {
        self.allow_unfold = allow;
        self
    }

    #[must_use]
    pub const fn with_allow_exit_focus_root(mut self, allow: bool) -> Self {
        self.allow_exit_focus_root = allow;
        self
    }

    #[must_use]
    pub const fn with_respect_occluders(mut self, respect: bool) -> Self {
        self.respect_occluders = respect;
        self
    }
}

/// View-local changes needed to return from a reveal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RevealRestore {
    pub source_id: GraphId,
    #[serde(default)]
    pub source_instance_id: Option<u64>,
    /// A missing entry or None inherits the document fold state, including undo and redo.
    /// When combining reveals, append both ancestor IDs and overrides in reveal order.
    pub previous_fold_overrides: Vec<(NodeId, Option<bool>)>,
    #[serde(default)]
    pub previous_container_fold_overrides: Vec<(NodeId, Option<bool>)>,
    pub viewport: ViewportTransform,
    pub unfolded_ancestors: Vec<NodeId>,
    #[serde(default)]
    pub unfolded_containers: Vec<NodeId>,
    /// The outer option records whether the reveal changed focus.
    pub previous_focus_root: Option<Option<NodeId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_selection: Option<Selection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) layout_focus: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) previous_layout:
        Option<std::collections::BTreeMap<NodeId, rustc_hash::FxHashMap<NodeId, CanvasPoint>>>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) previous_compaction:
        std::collections::BTreeMap<NodeId, rustc_hash::FxHashMap<NodeId, CanvasPoint>>,
}

impl RevealRestore {
    #[must_use]
    pub const fn new(source_id: GraphId, viewport: ViewportTransform) -> Self {
        Self {
            source_id,
            viewport,
            source_instance_id: None,
            previous_fold_overrides: Vec::new(),
            previous_container_fold_overrides: Vec::new(),
            unfolded_ancestors: Vec::new(),
            unfolded_containers: Vec::new(),
            previous_focus_root: None,
            previous_selection: None,
            layout_focus: None,
            previous_layout: None,
            previous_compaction: std::collections::BTreeMap::new(),
        }
    }
}

/// Visibility at the planned destination, or the result of a freshness check.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RevealOutcome {
    /// Target is completely inside the unobstructed safe region and nothing changed.
    #[default]
    Unchanged,
    /// Target is completely inside the unobstructed safe region after moving, unfolding, or unfocusing.
    Revealed,
    /// Target is visible in the unobstructed region, though one or more edges remain clipped.
    Partial,
    /// Target is completely occluded or locked outside every unobstructed region (0 px visible).
    Blocked,
    /// Plan was invalidated by concurrent document, layout, occluder, or camera changes.
    Stale,
}

impl RevealOutcome {
    /// Returns `true` when the target is at least partially visible at the planned destination.
    #[must_use]
    pub const fn is_visible(self) -> bool {
        matches!(self, Self::Unchanged | Self::Revealed | Self::Partial)
    }
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RevealPlan {
    pub source_id: GraphId,
    pub source_instance_id: Option<u64>,
    pub target_viewport: ViewportTransform,
    /// Requested translation after anchored zoom in view pixels.
    pub requested_delta_view: ViewPoint,
    /// Translation from the zoomed camera to the constrained destination in view pixels.
    pub applied_delta_view: ViewPoint,
    /// Target pixels outside the chosen unobstructed rectangle on each axis.
    pub remaining_clip_px: ViewSize,
    pub outcome: RevealOutcome,
    pub(crate) revisions: Option<crate::GraphRevisions>,
    pub(crate) scene_rev: u64,
    pub(crate) occluder_rev: u64,
    pub(crate) engine_size: ViewSize,
    pub(crate) planned_size: ViewSize,
    pub(crate) minimap: Option<ViewRect>,
    pub(crate) constraints: ViewportConstraints,
    pub(crate) zoom_range: crate::ZoomRange,
    pub(crate) safe_insets: Option<ViewInsets>,
    pub(crate) layout_generation: u64,
    pub(crate) live_targets: Vec<(NodeId, CanvasRect)>,
    pub(crate) start_viewport: ViewportTransform,
    pub moved: bool,
    pub oversized: bool,
    pub unfolded_ancestors: Vec<NodeId>,
    pub unfolded_containers: Vec<NodeId>,
    pub exit_focus_root: bool,
    pub restore: RevealRestore,
}

impl RevealRestore {
    #[must_use]
    pub fn with_previous_selection(mut self, selection: Selection) -> Self {
        self.previous_selection = Some(selection);
        self
    }

    #[must_use]
    pub fn pruned_previous_selection<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Option<Selection> {
        if self.document_key() != source.document_key() {
            return None;
        }
        let mut selection = self.previous_selection.clone()?;
        selection.nodes.retain(|&id| source.node(id).is_some());
        selection.edges.retain(|&id| source.edge(id).is_some());
        selection
            .structural_branches
            .retain(|&id| crate::HitTarget::StructuralBranch(id).exists_in(source));
        Some(selection)
    }

    #[must_use]
    pub const fn document_key(&self) -> crate::DocumentKey {
        crate::DocumentKey::new(self.source_id, self.source_instance_id)
    }

    /// Extend a restore point, keeping the first state observed for each ancestor.
    pub fn merge(&mut self, next: &Self) -> bool {
        if self.document_key() != next.document_key() {
            return false;
        }
        let mut seen: rustc_hash::FxHashSet<_> = self.unfolded_ancestors.iter().copied().collect();
        self.unfolded_ancestors.extend(
            next.unfolded_ancestors
                .iter()
                .copied()
                .filter(|id| seen.insert(*id)),
        );
        seen.clear();
        seen.extend(self.previous_fold_overrides.iter().map(|&(id, _)| id));
        self.previous_fold_overrides.extend(
            next.previous_fold_overrides
                .iter()
                .copied()
                .filter(|&(id, _)| seen.insert(id)),
        );
        seen.clear();
        seen.extend(self.unfolded_containers.iter().copied());
        self.unfolded_containers.extend(
            next.unfolded_containers
                .iter()
                .copied()
                .filter(|id| seen.insert(*id)),
        );
        seen.clear();
        seen.extend(
            self.previous_container_fold_overrides
                .iter()
                .map(|&(id, _)| id),
        );
        self.previous_container_fold_overrides.extend(
            next.previous_container_fold_overrides
                .iter()
                .copied()
                .filter(|&(id, _)| seen.insert(id)),
        );
        if self.previous_layout.is_none() {
            self.layout_focus = next.layout_focus;
            self.previous_layout.clone_from(&next.previous_layout);
            self.previous_compaction
                .clone_from(&next.previous_compaction);
        }
        self.previous_focus_root = self.previous_focus_root.or(next.previous_focus_root);
        self.previous_selection = self
            .previous_selection
            .take()
            .or_else(|| next.previous_selection.clone());
        true
    }
}

impl RevealPlan {
    /// Compose consecutive reveal phases for the same document. Distances accumulate in
    /// view pixels. Visibility and clipping describe the final phase.
    #[must_use]
    pub fn compose_two_phase(mut initial: Self, final_plan: Self) -> Self {
        if initial.outcome == RevealOutcome::Stale
            || final_plan.outcome == RevealOutcome::Stale
            || initial.document_key() != final_plan.document_key()
            || initial.revisions != final_plan.revisions
            || !initial.restore.merge(&final_plan.restore)
        {
            initial.outcome = RevealOutcome::Stale;
            return initial;
        }
        initial.exit_focus_root |= final_plan.exit_focus_root;
        initial
            .unfolded_ancestors
            .clone_from(&initial.restore.unfolded_ancestors);
        initial
            .unfolded_containers
            .clone_from(&initial.restore.unfolded_containers);
        initial.target_viewport = final_plan.target_viewport;
        initial.moved = initial.target_viewport != initial.start_viewport;
        let sum = |a: ViewPoint, b: ViewPoint| ViewPoint::new(a.x + b.x, a.y + b.y);
        initial.requested_delta_view = sum(
            initial.requested_delta_view,
            final_plan.requested_delta_view,
        );
        initial.applied_delta_view = sum(initial.applied_delta_view, final_plan.applied_delta_view);
        initial.remaining_clip_px = final_plan.remaining_clip_px;
        initial.oversized = final_plan.oversized;
        initial.outcome = match final_plan.outcome {
            RevealOutcome::Unchanged | RevealOutcome::Revealed => {
                if initial.moved
                    || initial.exit_focus_root
                    || !initial.unfolded_ancestors.is_empty()
                    || !initial.unfolded_containers.is_empty()
                {
                    RevealOutcome::Revealed
                } else {
                    RevealOutcome::Unchanged
                }
            }
            other => other,
        };
        initial
    }

    /// Returns `true` when the target is at least partially visible at the planned destination.
    #[must_use]
    pub const fn is_visible(&self) -> bool {
        self.outcome.is_visible()
    }

    /// Returns `true` when viewport constraints clipped part or all of the requested pan.
    #[must_use]
    pub fn is_constrained(&self) -> bool {
        (self.requested_delta_view.x - self.applied_delta_view.x).abs() > 1e-3
            || (self.requested_delta_view.y - self.applied_delta_view.y).abs() > 1e-3
    }

    #[must_use]
    pub const fn revisions(&self) -> Option<crate::GraphRevisions> {
        self.revisions
    }

    #[must_use]
    pub const fn scene_rev(&self) -> u64 {
        self.scene_rev
    }

    #[must_use]
    pub const fn occluder_rev(&self) -> u64 {
        self.occluder_rev
    }

    #[must_use]
    pub const fn start_viewport(&self) -> ViewportTransform {
        self.start_viewport
    }

    #[must_use]
    pub const fn document_key(&self) -> crate::DocumentKey {
        crate::DocumentKey::new(self.source_id, self.source_instance_id)
    }
}

/// Minimum screen translation to reveal a target, aligning oversized axes at the start.
#[must_use]
pub fn reveal_delta(target: ViewRect, safe: ViewRect) -> Option<ViewPoint> {
    fn axis(start: f32, len: f32, safe_start: f32, safe_len: f32) -> f32 {
        if len > safe_len || start < safe_start {
            safe_start - start
        } else if start + len > safe_start + safe_len {
            (safe_start + safe_len) - (start + len)
        } else {
            0.0
        }
    }
    if !target.is_positive_finite() || !safe.is_positive_finite() {
        return None;
    }
    Some(ViewPoint::new(
        axis(
            target.origin.x,
            target.size.width,
            safe.origin.x,
            safe.size.width,
        ),
        axis(
            target.origin.y,
            target.size.height,
            safe.origin.y,
            safe.size.height,
        ),
    ))
}

const SETTLE_SPEED_PX_PER_SEC: f64 = 4.0;
const SETTLE_LOG_ZOOM_PER_SEC: f64 = 0.01;
const VIEWPORT_HISTORY_CAPACITY: usize = 32;
const VIEWPORT_HISTORY_EPSILON: f32 = 1e-4;

/// Finite, positive zoom limits shared by interactive and programmatic camera operations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomRange {
    min: f32,
    max: f32,
}

impl ZoomRange {
    const DEFAULT: Self = Self { min: 0.1, max: 4.0 };

    /// Sorts valid endpoints. Any non-finite or non-positive endpoint uses the default range.
    #[must_use]
    pub const fn new(min: f32, max: f32) -> Self {
        if !valid_zoom(min) || !valid_zoom(max) {
            return Self::DEFAULT;
        }
        if min <= max {
            Self { min, max }
        } else {
            Self { min: max, max: min }
        }
    }

    #[must_use]
    pub const fn min(self) -> f32 {
        self.min
    }

    #[must_use]
    pub const fn max(self) -> f32 {
        self.max
    }

    /// Clamps to the range, using neutral zoom (`1.0`) for a NaN input.
    #[must_use]
    pub fn clamp(self, zoom: f32) -> f32 {
        let zoom = if zoom.is_nan() { 1.0 } else { zoom };
        zoom.clamp(self.min, self.max)
    }
}

impl Default for ZoomRange {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Current viewport transform.
///
/// `pan` is stored in canvas space and `zoom` is a positive scale factor.
/// Screen projection follows `(canvas + pan) * zoom`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewportTransform {
    pub pan: CanvasPoint,
    pub zoom: f32,
}

impl Default for ViewportTransform {
    fn default() -> Self {
        Self {
            pan: CanvasPoint::default(),
            zoom: 1.0,
        }
    }
}

impl ViewportTransform {
    pub fn to_affine_2d(self) -> [f32; 6] {
        let z = self.zoom;
        [z, 0., 0., z, z * self.pan.x, z * self.pan.y]
    }
    pub fn to_inverse_affine_2d(self) -> [f32; 6] {
        let z = self.zoom.recip();
        [z, 0., 0., z, -self.pan.x, -self.pan.y]
    }
    #[must_use]
    pub fn new(pan: CanvasPoint, zoom: f32) -> Option<Self> {
        let transform = Self { pan, zoom };
        transform.is_valid().then_some(transform)
    }

    #[must_use]
    pub fn is_valid(self) -> bool {
        self.pan.is_finite() && valid_zoom(self.zoom)
    }

    pub(crate) fn nearly_equals(self, other: Self) -> bool {
        let epsilon = VIEWPORT_HISTORY_EPSILON;
        (self.pan.x - other.pan.x).abs() <= epsilon
            && (self.pan.y - other.pan.y).abs() <= epsilon
            && (self.zoom - other.zoom).abs() <= epsilon * self.zoom.max(other.zoom)
    }

    /// Projects a canvas point into logical screen pixels.
    #[must_use]
    pub fn screen_point_for_canvas(self, canvas: CanvasPoint) -> Option<ViewPoint> {
        if !self.is_valid() || !canvas.is_finite() {
            return None;
        }
        let screen = ViewPoint {
            x: (canvas.x + self.pan.x) * self.zoom,
            y: (canvas.y + self.pan.y) * self.zoom,
        };
        screen.is_finite().then_some(screen)
    }

    /// Converts a logical screen-pixel point into canvas space.
    #[must_use]
    pub fn canvas_point_at_screen(self, screen: ViewPoint) -> Option<CanvasPoint> {
        if !self.is_valid() || !screen.is_finite() {
            return None;
        }
        let canvas = CanvasPoint {
            x: screen.x / self.zoom - self.pan.x,
            y: screen.y / self.zoom - self.pan.y,
        };
        canvas.is_finite().then_some(canvas)
    }
}

/// Viewport geometry and reserved screen space at a given camera transform.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ViewportMetrics {
    pub viewport: ViewportTransform,
    pub viewport_size: ViewSize,
    pub safe_insets: ViewInsets,
}

impl ViewportMetrics {
    #[must_use]
    pub const fn new(
        viewport: ViewportTransform,
        viewport_size: ViewSize,
        safe_insets: ViewInsets,
    ) -> Self {
        Self {
            viewport,
            viewport_size,
            safe_insets,
        }
    }

    #[must_use]
    pub fn full_view_rect(self) -> Option<ViewRect> {
        let rect = ViewRect::new(ViewPoint::default(), self.viewport_size);
        rect.is_positive_finite().then_some(rect)
    }

    #[must_use]
    pub fn safe_view_rect(self) -> Option<ViewRect> {
        self.safe_insets.inset_rect(self.viewport_size)
    }

    #[must_use]
    pub fn effective_safe_view_rect(self) -> Option<ViewRect> {
        self.safe_view_rect().or_else(|| self.full_view_rect())
    }

    #[must_use]
    pub fn safe_canvas_rect(self) -> Option<CanvasRect> {
        self.view_rect_to_canvas(self.safe_view_rect()?)
    }

    #[must_use]
    pub fn full_canvas_rect(self) -> Option<CanvasRect> {
        self.view_rect_to_canvas(self.full_view_rect()?)
    }

    #[must_use]
    pub fn canvas_to_view(self, point: CanvasPoint) -> Option<ViewPoint> {
        point.to_view_point(self.viewport)
    }

    #[must_use]
    pub fn view_to_canvas(self, point: ViewPoint) -> Option<CanvasPoint> {
        point.to_canvas_point(self.viewport)
    }

    #[must_use]
    pub fn canvas_rect_to_view(self, rect: CanvasRect) -> Option<ViewRect> {
        rect.to_view_rect(self.viewport)
    }

    #[must_use]
    pub fn view_rect_to_canvas(self, rect: ViewRect) -> Option<CanvasRect> {
        rect.to_canvas_rect(self.viewport)
    }
}

/// Named viewport and view-local focus to restore together.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ViewportBookmark {
    pub name: String,
    pub viewport: ViewportTransform,
    pub focus_root: Option<NodeId>,
}

impl ViewportBookmark {
    #[must_use]
    pub fn new(name: impl Into<String>, viewport: ViewportTransform) -> Self {
        Self {
            name: name.into(),
            viewport,
            focus_root: None,
        }
    }

    #[must_use]
    pub const fn with_focus_root(mut self, focus_root: Option<NodeId>) -> Self {
        self.focus_root = focus_root;
        self
    }
}

/// Bounded LIFO history of reveal return points and host-owned payloads.
#[derive(Debug, Clone)]
pub struct RevealReturnStack<T = ()> {
    entries: VecDeque<(RevealRestore, T)>,
    max_len: usize,
}

impl<T> Default for RevealReturnStack<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> RevealReturnStack<T> {
    pub const MAX_LEN: usize = 64;

    #[must_use]
    pub const fn new() -> Self {
        Self::with_max_len(Self::MAX_LEN)
    }

    #[must_use]
    pub const fn with_max_len(max_len: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            max_len,
        }
    }

    pub fn push(&mut self, restore: RevealRestore, payload: T) {
        if self.max_len == 0 {
            return;
        }
        if self.len() == self.max_len {
            self.entries.pop_front();
        }
        self.entries.push_back((restore, payload));
    }

    pub fn pop(&mut self) -> Option<(RevealRestore, T)> {
        self.entries.pop_back()
    }

    #[must_use]
    pub fn peek(&self) -> Option<&(RevealRestore, T)> {
        self.entries.back()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub const fn max_len(&self) -> usize {
        self.max_len
    }
}

/// Back and forward camera stops, bounded to 32 entries per direction.
#[derive(Debug, Default, Clone)]
pub struct ViewportHistory {
    back: VecDeque<ViewportTransform>,
    forward: VecDeque<ViewportTransform>,
}

impl ViewportHistory {
    /// Records a valid, distinct stop and clears any forward stops.
    pub fn push(&mut self, viewport: ViewportTransform) {
        if Self::push_distinct(&mut self.back, viewport) {
            self.forward.clear();
        }
    }

    pub fn go_back(&mut self, current: ViewportTransform) -> Option<ViewportTransform> {
        let target = Self::pop_distinct(&mut self.back, current)?;
        Self::push_distinct(&mut self.forward, current);
        Some(target)
    }

    pub fn go_forward(&mut self, current: ViewportTransform) -> Option<ViewportTransform> {
        let target = Self::pop_distinct(&mut self.forward, current)?;
        Self::push_distinct(&mut self.back, current);
        Some(target)
    }

    #[must_use]
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    #[must_use]
    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn clear(&mut self) {
        self.back.clear();
        self.forward.clear();
    }

    fn push_distinct(stack: &mut VecDeque<ViewportTransform>, viewport: ViewportTransform) -> bool {
        if !viewport.is_valid()
            || stack
                .back()
                .is_some_and(|last| last.nearly_equals(viewport))
        {
            return false;
        }
        if stack.len() == VIEWPORT_HISTORY_CAPACITY {
            stack.pop_front();
        }
        stack.push_back(viewport);
        true
    }

    fn pop_distinct(
        stack: &mut VecDeque<ViewportTransform>,
        current: ViewportTransform,
    ) -> Option<ViewportTransform> {
        while let Some(target) = stack.pop_back() {
            if !target.nearly_equals(current) {
                return Some(target);
            }
        }
        None
    }
}

/// Complete translate-extent constraint pairing a viewport size with canvas bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TranslateExtent {
    pub viewport_size: ViewSize,
    pub extent: CanvasRect,
}

/// Optional pan constraints for a viewport transform.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct ViewportConstraints {
    pub translate_extent: Option<TranslateExtent>,
    pub world_extent: Option<CanvasRect>,
}

impl ViewportConstraints {
    #[must_use]
    pub const fn unconstrained() -> Self {
        Self {
            translate_extent: None,
            world_extent: None,
        }
    }

    #[must_use]
    pub const fn with_translate_extent(viewport_size: ViewSize, extent: CanvasRect) -> Self {
        Self {
            translate_extent: Some(TranslateExtent {
                viewport_size,
                extent,
            }),
            world_extent: None,
        }
    }

    /// Sets a world-space extent resolved using the current viewport dimensions.
    #[must_use]
    pub const fn with_world_extent(extent: CanvasRect) -> Self {
        Self {
            translate_extent: None,
            world_extent: Some(extent),
        }
    }

    #[must_use]
    pub fn for_viewport(mut self, viewport_size: ViewSize) -> Self {
        if let Some(extent) = self.world_extent.take() {
            self.translate_extent = Some(TranslateExtent {
                viewport_size,
                extent,
            });
        }
        self
    }
}

/// Time response of a camera move. A damping ratio of one is critically damped.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub enum CameraCurve {
    #[default]
    EaseOutCubic,
    Spring {
        response_secs: f32,
        damping_ratio: f32,
    },
}

/// Duration and curve for an opt-in camera transition. Springs settle by tolerance.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ViewportTransition {
    pub duration_secs: f32,
    pub curve: CameraCurve,
}

impl ViewportTransition {
    pub const INSTANT: Self = Self::millis(0);
    pub const FAST: Self = Self {
        duration_secs: 0.18,
        ..Self::INSTANT
    };
    pub const SMOOTH: Self = Self {
        duration_secs: 0.28,
        ..Self::INSTANT
    };
    pub const SPRING: Self = Self::spring(0.24, 1.0);

    #[must_use]
    pub const fn instant() -> Self {
        Self::INSTANT
    }

    #[must_use]
    pub const fn millis(ms: u32) -> Self {
        Self::seconds(ms as f32 * 0.001)
    }

    #[must_use]
    pub const fn seconds(secs: f32) -> Self {
        Self {
            duration_secs: secs,
            curve: CameraCurve::EaseOutCubic,
        }
    }

    #[must_use]
    pub const fn spring(response_secs: f32, damping_ratio: f32) -> Self {
        Self {
            duration_secs: response_secs,
            curve: CameraCurve::Spring {
                response_secs,
                damping_ratio,
            },
        }
    }

    #[must_use]
    pub const fn with_curve(self, curve: CameraCurve) -> Self {
        Self { curve, ..self }
    }

    #[must_use]
    pub const fn curve(self) -> CameraCurve {
        self.curve
    }

    fn pan_carry_secs(self) -> f64 {
        match self.curve {
            CameraCurve::Spring { response_secs, .. } => {
                f64::from(response_secs.clamp(0.01, 5.0)) / std::f64::consts::TAU
            }
            CameraCurve::EaseOutCubic => f64::from(self.duration_secs.clamp(0.01, 5.0)) / 3.0,
        }
    }
}

/// Exponential decay of the screen velocity after a pan release.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct PanInertia {
    /// Positive rates below 1 per second are raised to 1 at launch. Coasts last at most 10 seconds.
    pub decay_rate: f32,
    /// Minimum release speed after capping, bounded below by the stop speed.
    pub launch_speed_px_per_sec: f32,
    /// Termination speed for a flick already in progress.
    pub stop_speed_px_per_sec: f32,
    pub max_speed_px_per_sec: f32,
}

impl Default for PanInertia {
    fn default() -> Self {
        Self {
            decay_rate: 8.5,
            launch_speed_px_per_sec: 180.0,
            stop_speed_px_per_sec: 5.0,
            max_speed_px_per_sec: 3200.0,
        }
    }
}

impl PanInertia {
    #[must_use]
    pub const fn with_launch_speed(mut self, px_per_sec: f32) -> Self {
        self.launch_speed_px_per_sec = px_per_sec;
        self
    }

    #[must_use]
    pub const fn with_stop_speed(mut self, px_per_sec: f32) -> Self {
        self.stop_speed_px_per_sec = px_per_sec;
        self
    }

    #[must_use]
    pub const fn with_max_speed(mut self, px_per_sec: f32) -> Self {
        self.max_speed_px_per_sec = px_per_sec;
        self
    }

    #[must_use]
    pub const fn with_decay_rate(mut self, decay_rate: f32) -> Self {
        self.decay_rate = decay_rate;
        self
    }

    #[must_use]
    pub fn crisp() -> Self {
        Self {
            decay_rate: 11.0,
            launch_speed_px_per_sec: 200.0,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn smooth() -> Self {
        Self {
            decay_rate: 6.5,
            launch_speed_px_per_sec: 140.0,
            ..Self::default()
        }
    }
}

// Derivatives of pan and ln(zoom) are independent of the screen anchor. This lets
// successive moves hand off velocity even when they use different anchors.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Velocity {
    x: f64,
    y: f64,
    log_zoom: f64,
}

#[derive(Debug, Clone, Copy)]
struct Flight {
    from: ViewportTransform,
    target: ViewportTransform,
    anchor_screen: Option<ViewPoint>,
    zoom_range: ZoomRange,
    is_wheel_smooth: bool,
    elapsed: f64,
    incoming: Option<Velocity>,
    velocity: Velocity,
    transition: ViewportTransition,
}

#[derive(Debug, Clone, Copy)]
enum ViewportMotion {
    EaseOut {
        flight: Flight,
        duration: f64,
    },
    Spring {
        flight: Flight,
        omega: f64,
        damping: f64,
        max_elapsed_secs: f64,
    },
    Coast {
        elapsed: f64,
        pan: [f64; 2],
        zoom: f32,
        velocity: Velocity,
        inertia: PanInertia,
    },
}

impl ViewportMotion {
    fn velocity(self) -> Option<Velocity> {
        match self {
            Self::EaseOut { flight, .. } | Self::Spring { flight, .. } => {
                if flight.elapsed == 0.0 {
                    flight.incoming
                } else {
                    Some(flight.velocity)
                }
            }
            Self::Coast { velocity, .. } => Some(velocity),
        }
    }
}

use crate::motion::DampedSpringResponse as Response;

impl Flight {
    fn sample(
        &mut self,
        response: Response,
        size: ViewSize,
        spring: bool,
    ) -> Option<ViewportTransform> {
        let anchor = self
            .anchor_screen
            .unwrap_or(ViewPoint::new(size.width * 0.5, size.height * 0.5));
        let incoming = self.incoming.unwrap_or_default();
        let z0 = f64::from(self.from.zoom);
        let z1 = f64::from(self.target.zoom);
        let (dz, vz) = response.sample((z0 / z1).ln(), incoming.log_zoom);
        // The anchor is projected with the same zoom that the renderer will receive.
        let zoom = f64::from(self.zoom_range.clamp((z1 * dz.exp()) as f32));
        let vz = bounded_velocity(
            zoom,
            vz,
            (
                f64::from(self.zoom_range.min()),
                f64::from(self.zoom_range.max()),
            ),
        );
        let axis = |screen: f32, from: f32, to: f32, pan_speed: f64| {
            let a = f64::from(screen);
            let start = a / z0 - f64::from(from);
            let end = a / z1 - f64::from(to);
            let distance = start - end;
            let velocity = -pan_speed - a / z0 * incoming.log_zoom;
            // Capping the destination alone would let the inherited slope overshoot it.
            // Shorten the pan response on constrained axes while preserving the initial slope.
            let (offset, speed) = if self.is_wheel_smooth
                && velocity != 0.0
                && distance / -velocity <= self.transition.pan_carry_secs()
            {
                let time = distance / -velocity;
                if time <= 0.0 {
                    (0.0, 0.0)
                } else if spring {
                    let decay = (-self.elapsed / time).exp();
                    (distance * decay, velocity * decay)
                } else {
                    let r = (1.0 - self.elapsed / (3.0 * time)).max(0.0);
                    (distance * r.powi(3), velocity * r * r)
                }
            } else {
                response.sample(distance, velocity)
            };
            // Finish wheel braking when the residual is within the rendered pan's precision.
            let pan = a / zoom - end;
            let (offset, speed) =
                if self.is_wheel_smooth && offset.abs() <= pan.abs() * f64::from(f32::EPSILON) {
                    (0.0, 0.0)
                } else {
                    (offset, speed)
                };
            ((pan - offset) as f32, offset, speed, -speed - a / zoom * vz)
        };
        let (x, dx, vx, px) = axis(anchor.x, self.from.pan.x, self.target.pan.x, incoming.x);
        let (y, dy, vy, py) = axis(anchor.y, self.from.pan.y, self.target.pan.y, incoming.y);
        self.velocity = Velocity {
            x: px,
            y: py,
            log_zoom: vz,
        };
        if spring
            && dx.hypot(dy) * zoom < 0.25
            && vx.hypot(vy) * zoom < SETTLE_SPEED_PX_PER_SEC
            && dz.abs() < 0.0005
            && vz.abs() < SETTLE_LOG_ZOOM_PER_SEC
        {
            return None;
        }
        ViewportTransform::new(CanvasPoint::new(x, y), zoom as f32)
    }
}

/// Synchronous camera animation driven by the host's frame clock. An idle animator has no work.
#[derive(Debug, Default, Clone)]
pub struct ViewportAnimator {
    motion: Option<ViewportMotion>,
}

impl ViewportAnimator {
    #[must_use]
    pub fn viewport_motion_kind(&self) -> ViewportMotionKind {
        match self.motion.as_ref() {
            None => ViewportMotionKind::Idle,
            Some(ViewportMotion::Coast { .. }) => ViewportMotionKind::Panning,
            Some(
                ViewportMotion::EaseOut { flight, .. } | ViewportMotion::Spring { flight, .. },
            ) if flight.from.zoom != flight.target.zoom
                || flight
                    .incoming
                    .is_some_and(|velocity| velocity.log_zoom != 0.0) =>
            {
                ViewportMotionKind::Zooming
            }
            Some(_) => ViewportMotionKind::Panning,
        }
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.motion.is_some()
    }

    /// Returns the constrained destination. Coasting has no fixed destination.
    #[must_use]
    pub fn target(&self) -> Option<ViewportTransform> {
        self.flight().map(|flight| flight.target)
    }

    fn flight(&self) -> Option<&Flight> {
        match self.motion.as_ref()? {
            ViewportMotion::EaseOut { flight, .. } | ViewportMotion::Spring { flight, .. } => {
                Some(flight)
            }
            ViewportMotion::Coast { .. } => None,
        }
    }

    /// Only smooth wheel events accumulate onto a previous wheel destination.
    #[must_use]
    pub fn wheel_smoothing_target(&self) -> Option<ViewportTransform> {
        self.flight()
            .filter(|flight| flight.is_wheel_smooth)
            .map(|flight| flight.target)
    }

    /// Forward displacement that brakes the incoming pan at the new response rate.
    pub(crate) fn active_pan_carry(
        &self,
        current: ViewportTransform,
        transition: ViewportTransition,
    ) -> Option<CanvasPoint> {
        let motion = self.motion?;
        let velocity = motion.velocity()?;
        let dt = transition.pan_carry_secs();
        let carry = match motion {
            ViewportMotion::Coast { inertia, .. } => {
                let dt = dt.min(f64::from(inertia.decay_rate).recip());
                CanvasPoint::new((velocity.x * dt) as f32, (velocity.y * dt) as f32)
            }
            ViewportMotion::EaseOut { flight, .. } | ViewportMotion::Spring { flight, .. } => {
                // Retain only the remaining translation. The new wheel zoom will
                // project its own anchor, which may differ from the previous one.
                let anchor = flight.anchor_screen.unwrap_or_default();
                let axis = |speed: f64, remaining: f32, screen: f32| {
                    if flight.is_wheel_smooth {
                        return remaining - (screen / flight.target.zoom - screen / current.zoom);
                    }
                    ((speed * dt) as f32).clamp(remaining.min(0.0), remaining.max(0.0))
                };
                CanvasPoint::new(
                    axis(velocity.x, flight.target.pan.x - current.pan.x, anchor.x),
                    axis(velocity.y, flight.target.pan.y - current.pan.y, anchor.y),
                )
            }
        };
        carry.is_finite().then_some(carry)
    }

    pub(crate) fn mark_wheel_smoothing(&mut self) {
        if let Some(
            ViewportMotion::EaseOut { flight, .. } | ViewportMotion::Spring { flight, .. },
        ) = &mut self.motion
        {
            flight.is_wheel_smooth = true;
        }
    }

    /// Returns the initial viewport, or the exact constrained target on an instant transition.
    pub fn start(
        &mut self,
        from: ViewportTransform,
        target: ViewportTransform,
        transition: ViewportTransition,
        constraints: ViewportConstraints,
    ) -> Option<ViewportTransform> {
        self.start_anchored(from, target, None, transition, constraints)
    }

    /// Interpolates the world point under the supplied anchor, defaulting to the viewport center.
    pub fn start_anchored(
        &mut self,
        from: ViewportTransform,
        target: ViewportTransform,
        anchor_screen: impl Into<Option<ViewPoint>>,
        transition: ViewportTransition,
        constraints: ViewportConstraints,
    ) -> Option<ViewportTransform> {
        self.start_with_zoom_range(
            from,
            target,
            anchor_screen,
            transition,
            constraints,
            ZoomRange::default(),
        )
    }

    /// Starts an anchored move with zoom limits applied to the endpoints and every sample.
    pub fn start_with_zoom_range(
        &mut self,
        from: ViewportTransform,
        target: ViewportTransform,
        anchor_screen: impl Into<Option<ViewPoint>>,
        transition: ViewportTransition,
        constraints: ViewportConstraints,
        zoom_range: ZoomRange,
    ) -> Option<ViewportTransform> {
        let constrain = |mut v: ViewportTransform| {
            if !v.is_valid() {
                return None;
            }
            v.zoom = zoom_range.clamp(v.zoom);
            constrain_viewport(v, constraints)
        };
        let target = constrain(target)?;
        let anchor_screen = anchor_screen.into().filter(|p| p.is_finite());
        if self.flight().is_some_and(|flight| {
            flight.target == target
                && flight.anchor_screen == anchor_screen
                && flight.transition == transition
                && flight.zoom_range == zoom_range
        }) {
            return constrain(from);
        }
        let incoming = self.motion.take().and_then(ViewportMotion::velocity);
        let Some(from) = constrain(from) else {
            return Some(target);
        };
        if from == target
            && (!matches!(transition.curve, CameraCurve::Spring { .. })
                || incoming.is_none_or(|v| {
                    v.x.hypot(v.y) * f64::from(from.zoom) < SETTLE_SPEED_PX_PER_SEC
                        && v.log_zoom.abs() < SETTLE_LOG_ZOOM_PER_SEC
                }))
        {
            return Some(target);
        }
        let flight = Flight {
            from,
            target,
            zoom_range,
            is_wheel_smooth: false,
            anchor_screen,
            elapsed: 0.0,
            incoming,
            velocity: Velocity::default(),
            transition,
        };
        self.motion = Some(match transition.curve {
            CameraCurve::EaseOutCubic
                if transition.duration_secs.is_finite() && transition.duration_secs > 0.0 =>
            {
                ViewportMotion::EaseOut {
                    flight,
                    duration: transition.duration_secs.into(),
                }
            }
            CameraCurve::Spring {
                response_secs,
                damping_ratio,
            } if response_secs.is_finite()
                && response_secs > 0.0
                && damping_ratio.is_finite()
                && damping_ratio > 0.0 =>
            {
                let response_secs = f64::from(response_secs.clamp(0.01, 5.0));
                ViewportMotion::Spring {
                    flight,
                    omega: std::f64::consts::TAU / response_secs,
                    damping: f64::from(damping_ratio.clamp(0.15, 4.0)),
                    max_elapsed_secs: (response_secs * 25.0).max(4.0),
                }
            }
            _ => return Some(target),
        });
        Some(from)
    }

    /// Starts a flick with a screen-space velocity in logical pixels per second.
    pub fn start_coast(
        &mut self,
        from: ViewportTransform,
        velocity_px_per_sec: ViewDelta,
        inertia: PanInertia,
        constraints: ViewportConstraints,
    ) -> Option<ViewportTransform> {
        self.cancel();
        let current = constrain_viewport(from, constraints)?;
        let velocity = velocity_px_per_sec;
        let speed = velocity.x.hypot(velocity.y);
        let launch_floor = inertia
            .launch_speed_px_per_sec
            .max(inertia.stop_speed_px_per_sec);
        if [
            speed,
            inertia.decay_rate,
            inertia.stop_speed_px_per_sec,
            inertia.max_speed_px_per_sec,
        ]
        .into_iter()
        .all(|v| v.is_finite() && v > 0.0)
            && inertia.launch_speed_px_per_sec.is_finite()
            && inertia.launch_speed_px_per_sec >= 0.0
            && speed.min(inertia.max_speed_px_per_sec) >= launch_floor
        {
            let scale = f64::from((inertia.max_speed_px_per_sec / speed).min(1.0))
                / f64::from(current.zoom);
            let mut inertia = inertia;
            inertia.decay_rate = inertia.decay_rate.max(1.0);
            self.motion = Some(ViewportMotion::Coast {
                elapsed: 0.0,
                pan: [f64::from(current.pan.x), f64::from(current.pan.y)],
                zoom: current.zoom,
                velocity: Velocity {
                    x: f64::from(velocity.x) * scale,
                    y: f64::from(velocity.y) * scale,
                    log_zoom: 0.0,
                },
                inertia,
            });
        }
        Some(current)
    }

    /// Advances the motion using the current viewport dimensions and translate constraints.
    pub fn advance(
        &mut self,
        dt_secs: f32,
        viewport_size: ViewSize,
        constraints: ViewportConstraints,
    ) -> Option<ViewportTransform> {
        if !dt_secs.is_finite() || dt_secs <= 0.0 {
            return None;
        }
        let constraints = constraints.for_viewport(viewport_size);
        let mut motion = self.motion.take()?;
        let dt = f64::from(dt_secs);
        let (flight, response, spring) = match &mut motion {
            ViewportMotion::EaseOut { flight, duration } => {
                flight.elapsed += dt;
                if flight.elapsed >= *duration {
                    return constrain_viewport(flight.target, constraints);
                }
                let response =
                    Response::cubic(flight.elapsed, *duration, flight.incoming.is_some());
                (flight, response, false)
            }
            ViewportMotion::Spring {
                flight,
                omega,
                damping,
                max_elapsed_secs,
            } => {
                flight.elapsed += dt;
                if flight.elapsed >= *max_elapsed_secs {
                    return constrain_viewport(flight.target, constraints);
                }
                let response = Response::spring(flight.elapsed, *omega, *damping);
                (flight, response, true)
            }
            ViewportMotion::Coast {
                pan,
                zoom,
                velocity,
                inertia,
                elapsed,
            } => {
                const MAX_COAST_SECS: f64 = 10.0;
                let dt = dt.min(MAX_COAST_SECS - *elapsed);
                *elapsed += dt;
                let previous = *pan;
                let rate = f64::from(inertia.decay_rate);
                let factor = (-rate * dt).exp();
                let travel = -(-rate * dt).exp_m1() / rate;
                let bounds = pan_bounds(*zoom, constraints)?;
                for ((pos, speed), limits) in pan
                    .iter_mut()
                    .zip([&mut velocity.x, &mut velocity.y])
                    .zip(bounds)
                {
                    *pos = (*pos + *speed * travel).clamp(limits.0, limits.1);
                    *speed = bounded_velocity(*pos, *speed * factor, limits);
                }
                let next =
                    ViewportTransform::new(CanvasPoint::new(pan[0] as f32, pan[1] as f32), *zoom)?;
                // Compare the accumulator so subpixel steps survive f32 rounding.
                if *elapsed < MAX_COAST_SECS
                    && *pan != previous
                    && factor < 1.0
                    && velocity.x.hypot(velocity.y) * f64::from(*zoom)
                        >= f64::from(inertia.stop_speed_px_per_sec)
                {
                    self.motion = Some(motion);
                }
                return Some(next);
            }
        };
        if viewport_size.is_positive_finite()
            && let Some(candidate) = flight.sample(response, viewport_size, spring)
            && let Some(next) = constrain_viewport(candidate, constraints)
        {
            let [x, y] = pan_bounds(next.zoom, constraints)?;
            flight.velocity.x = bounded_velocity(f64::from(next.pan.x), flight.velocity.x, x);
            flight.velocity.y = bounded_velocity(f64::from(next.pan.y), flight.velocity.y, y);
            self.motion = Some(motion);
            return Some(next);
        }
        constrain_viewport(flight.target, constraints)
    }

    pub fn cancel(&mut self) -> bool {
        self.motion.take().is_some()
    }

    /// Re-clamps the destination and velocity while preserving the remaining flight time.
    pub(crate) fn reconstrain(
        &mut self,
        current: ViewportTransform,
        camera: crate::CameraSettings,
    ) {
        let constraints = camera.constraints;
        let Some(mut motion) = self.motion.take() else {
            return;
        };
        let incoming = motion.velocity().unwrap_or_default();
        match &mut motion {
            ViewportMotion::EaseOut {
                flight,
                duration: remaining,
            }
            | ViewportMotion::Spring {
                flight,
                max_elapsed_secs: remaining,
                ..
            } => {
                let Some(from) = camera.constrain(current) else {
                    return;
                };
                flight.zoom_range = camera.zoom_range;
                let Some(target) = camera.constrain(flight.target) else {
                    return;
                };
                let Some([x, y]) = pan_bounds(from.zoom, constraints) else {
                    return;
                };
                let velocity = Velocity {
                    x: bounded_velocity(f64::from(from.pan.x), incoming.x, x),
                    y: bounded_velocity(f64::from(from.pan.y), incoming.y, y),
                    log_zoom: bounded_velocity(
                        f64::from(from.zoom),
                        incoming.log_zoom,
                        (
                            camera.zoom_range.min().into(),
                            camera.zoom_range.max().into(),
                        ),
                    ),
                };
                if from == target && velocity == Velocity::default() {
                    return;
                }
                if from != current || target != flight.target || incoming != velocity {
                    *remaining -= flight.elapsed;
                    *flight = Flight {
                        from,
                        target,
                        elapsed: 0.0,
                        incoming: Some(velocity),
                        velocity,
                        ..*flight
                    };
                }
            }
            ViewportMotion::Coast {
                pan,
                zoom,
                velocity,
                ..
            } => {
                *zoom = camera.zoom_range.clamp(*zoom);
                let Some(bounds) = pan_bounds(*zoom, constraints) else {
                    return;
                };
                for ((position, speed), limits) in pan
                    .iter_mut()
                    .zip([&mut velocity.x, &mut velocity.y])
                    .zip(bounds)
                {
                    *position = position.clamp(limits.0, limits.1);
                    *speed = bounded_velocity(*position, *speed, limits);
                }
                if velocity.x == 0.0 && velocity.y == 0.0 {
                    return;
                }
            }
        }
        self.motion = Some(motion);
    }
}

/// Uncompress the previous displacement before adding another screen delta. This
/// keeps the response independent of event frequency and makes reversal continuous.
pub(crate) fn direct_pan_viewport(
    current: ViewportTransform,
    delta: ViewDelta,
    constraints: ViewportConstraints,
    resistance: f32,
) -> Option<ViewportTransform> {
    if resistance <= 0. || !resistance.is_finite() || constraints.translate_extent.is_none() {
        return pan_viewport(current, delta, constraints);
    }
    let bound = constrain_viewport(current, constraints)?;
    let r = f64::from(resistance.min(0.95));
    let scale = f64::from(current.zoom);
    let limit = 120. / scale;
    let raw = |x: f32, wall: f32, d: f32| {
        let offset = f64::from(x) - f64::from(wall);
        let excess = offset / ((1. - r) * (1. - offset.abs() / limit).max(1e-7));
        (f64::from(wall) + excess + f64::from(d) / scale) as f32
    };
    let requested = ViewportTransform::new(
        CanvasPoint::new(
            raw(current.pan.x, bound.pan.x, delta.x),
            raw(current.pan.y, bound.pan.y, delta.y),
        ),
        current.zoom,
    )?;
    let wall = constrain_viewport(requested, constraints)?;
    let compress = |x: f32, wall: f32| {
        let excess = (f64::from(x) - f64::from(wall)) * (1. - r);
        (f64::from(wall) + excess / (1. + excess.abs() / limit)) as f32
    };
    ViewportTransform::new(
        CanvasPoint::new(
            compress(requested.pan.x, wall.pan.x),
            compress(requested.pan.y, wall.pan.y),
        ),
        current.zoom,
    )
}

/// Applies a screen-pixel pan delta to the current viewport.
#[must_use]
pub fn pan_viewport(
    current: ViewportTransform,
    screen_delta: ViewDelta,
    constraints: ViewportConstraints,
) -> Option<ViewportTransform> {
    if !current.is_valid() || !screen_delta.is_finite() {
        return None;
    }
    let next = ViewportTransform::new(
        CanvasPoint {
            x: current.pan.x + screen_delta.x / current.zoom,
            y: current.pan.y + screen_delta.y / current.zoom,
        },
        current.zoom,
    )?;
    constrain_viewport(next, constraints)
}

/// Applies an anchored zoom keeping `anchor_screen` pinned to the same canvas point.
#[must_use]
pub fn zoom_viewport(
    current: ViewportTransform,
    anchor_screen: ViewPoint,
    target_zoom: f32,
    min_zoom: f32,
    max_zoom: f32,
    constraints: ViewportConstraints,
) -> Option<ViewportTransform> {
    if !current.is_valid() || !anchor_screen.is_finite() || !valid_zoom(target_zoom) {
        return None;
    }
    let clamped = ZoomRange::new(min_zoom, max_zoom).clamp(target_zoom);
    if clamped == current.zoom {
        return constrain_viewport(current, constraints);
    }
    let next = ViewportTransform::new(
        CanvasPoint {
            x: current.pan.x + anchor_screen.x / clamped - anchor_screen.x / current.zoom,
            y: current.pan.y + anchor_screen.y / clamped - anchor_screen.y / current.zoom,
        },
        clamped,
    )?;
    constrain_viewport(next, constraints)
}

/// Constrains a viewport transform against optional translate extent bounds.
#[must_use]
pub fn constrain_viewport(
    transform: ViewportTransform,
    constraints: ViewportConstraints,
) -> Option<ViewportTransform> {
    if !transform.is_valid() {
        return None;
    }
    let [x, y] = pan_bounds(transform.zoom, constraints)?;
    ViewportTransform::new(
        CanvasPoint::new(
            f64::from(transform.pan.x).clamp(x.0, x.1) as f32,
            f64::from(transform.pan.y).clamp(y.0, y.1) as f32,
        ),
        transform.zoom,
    )
}

fn bounded_velocity(pos: f64, velocity: f64, (min, max): (f64, f64)) -> f64 {
    if (pos <= min && velocity < 0.0) || (pos >= max && velocity > 0.0) {
        0.0
    } else {
        velocity
    }
}

fn pan_bounds(zoom: f32, constraints: ViewportConstraints) -> Option<[(f64, f64); 2]> {
    let Some(TranslateExtent {
        viewport_size,
        extent,
    }) = constraints.translate_extent
    else {
        return Some([(f64::NEG_INFINITY, f64::INFINITY); 2]);
    };
    if !viewport_size.is_positive_finite() || !extent.is_positive_finite() {
        return None;
    }
    let max = extent.checked_max()?;
    let axis = |visible: f32, min: f32, max: f32| {
        let lower = visible - max;
        let upper = -min;
        if lower <= upper {
            (f64::from(lower), f64::from(upper))
        } else {
            let center = f64::from((lower + upper) * 0.5);
            (center, center)
        }
    };
    Some([
        axis(viewport_size.width / zoom, extent.origin.x, max.x),
        axis(viewport_size.height / zoom, extent.origin.y, max.y),
    ])
}

/// Fits a canvas rectangle into a viewport with symmetric screen-pixel padding.
#[must_use]
pub fn fit_viewport(
    bounds: CanvasRect,
    viewport: ViewSize,
    padding_in_view: f32,
    min_zoom: f32,
    max_zoom: f32,
) -> Option<ViewportTransform> {
    if !padding_in_view.is_finite() || padding_in_view < 0.0 {
        return None;
    }
    fit_viewport_with_insets(
        bounds,
        viewport,
        ViewInsets::all(padding_in_view),
        min_zoom,
        max_zoom,
    )
}

/// Fits the content into the remaining viewport and aligns the two centers.
#[must_use]
pub fn fit_viewport_with_insets(
    bounds: CanvasRect,
    viewport: ViewSize,
    insets: ViewInsets,
    min_zoom: f32,
    max_zoom: f32,
) -> Option<ViewportTransform> {
    if !bounds.is_positive_finite() {
        return None;
    }
    let safe = insets.inset_rect(viewport)?;
    let anchor = safe.center()?;
    let zoom = ZoomRange::new(min_zoom, max_zoom)
        .clamp((safe.size.width / bounds.size.width).min(safe.size.height / bounds.size.height));
    let center = bounds.center()?;
    ViewportTransform::new(
        CanvasPoint::new(anchor.x / zoom - center.x, anchor.y / zoom - center.y),
        zoom,
    )
}

/// Fit into the largest usable zoom beside a panel, preferring less off-center fits.
/// A panel covering the whole safe area falls back to the original padded fit.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn fit_viewport_avoiding_panel(
    bounds: CanvasRect,
    viewport_size: ViewSize,
    base_insets: ViewInsets,
    panel: Option<ViewRect>,
    padding_px: f32,
    min_zoom: f32,
    max_zoom: f32,
    constraints: ViewportConstraints,
) -> Option<ViewportTransform> {
    fit_viewport_avoiding_panels(
        bounds,
        viewport_size,
        base_insets,
        panel.as_slice(),
        padding_px,
        min_zoom,
        max_zoom,
        constraints,
    )
}

/// Fit within the maximal free areas left by all panels.
#[allow(clippy::too_many_arguments)]
pub fn fit_viewport_avoiding_panels(
    bounds: CanvasRect,
    viewport_size: ViewSize,
    base_insets: ViewInsets,
    panels: &[ViewRect],
    padding_px: f32,
    min_zoom: f32,
    max_zoom: f32,
    constraints: ViewportConstraints,
) -> Option<ViewportTransform> {
    let base = base_insets.expanded(padding_px);
    let safe = base.inset_rect(viewport_size)?;
    let center = safe.center()?;
    let fit = |insets| {
        constrain_viewport(
            fit_viewport_with_insets(bounds, viewport_size, insets, min_zoom, max_zoom)?,
            constraints,
        )
    };
    if !panels.iter().any(|p| p.intersects(safe)) {
        return fit(base);
    }
    let mut areas = Vec::new();
    crate::maximal_free_rects_into(safe, panels, 0., &mut Vec::new(), &mut areas);
    areas
        .into_iter()
        .filter_map(|area| {
            let insets = ViewInsets::new(
                area.origin.y,
                viewport_size.width - area.origin.x - area.size.width,
                viewport_size.height - area.origin.y - area.size.height,
                area.origin.x,
            );
            let target = fit(insets)?;
            let projected = bounds.to_view_rect(target)?;
            let full = crate::geometry::contains_rect(area, projected);
            let visible = area
                .intersect(projected)
                .map_or(0., |r| f64::from(r.size.width) * f64::from(r.size.height));
            let distance = projected.center()?.distance_to(center);
            Some((target, full, visible, distance))
        })
        .max_by(|a, b| {
            a.1.cmp(&b.1)
                .then_with(|| a.2.total_cmp(&b.2))
                .then_with(|| a.0.zoom.total_cmp(&b.0.zoom))
                .then_with(|| b.3.total_cmp(&a.3))
        })
        .map(|(target, ..)| target)
        .or_else(|| fit(base))
}

const fn valid_zoom(zoom: f32) -> bool {
    zoom.is_finite() && zoom > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiny_decay_and_unrepresentable_pan_steps_terminate() {
        let mut animator = ViewportAnimator::default();
        let size = ViewSize::new(800., 600.);
        let free = ViewportConstraints::default();
        for (x, frames) in [(0., 601), (1e30, 1)] {
            let from = ViewportTransform::new(CanvasPoint::new(x, 0.), 1.).unwrap();
            animator.start_coast(
                from,
                ViewDelta::new(2000., 0.),
                PanInertia::default()
                    .with_decay_rate(1e-20)
                    .with_stop_speed(f32::MIN_POSITIVE),
                free,
            );
            assert!(animator.is_active());
            for _ in 0..frames {
                if !animator.is_active() {
                    break;
                }
                let next = animator.advance(1. / 60., size, free).unwrap();
                assert!(next.is_valid());
                if x == 0. {
                    assert!(next.pan.x < 2001.);
                }
            }
            assert!(!animator.is_active());
        }
    }

    #[test]
    fn reveal_delta_aligns_each_axis_independently() {
        let safe = ViewRect::new(ViewPoint::new(10., 20.), ViewSize::new(100., 80.));
        assert_eq!(reveal_delta(safe, safe), Some(ViewPoint::default()));
        for (origin, size, delta) in [
            ((8., 90.), (10., 13.), (2., -3.)),
            ((109., 19.), (10., 10.), (-9., 1.)),
            ((50., 60.), (101., 81.), (-40., -40.)),
            ((10., 15.), (200., 400.), (0., 5.)),
        ] {
            let target = ViewRect::new(
                ViewPoint::new(origin.0, origin.1),
                ViewSize::new(size.0, size.1),
            );
            assert_eq!(
                reveal_delta(target, safe),
                Some(ViewPoint::new(delta.0, delta.1))
            );
        }
        for invalid in [
            ViewRect::default(),
            ViewRect::new(ViewPoint::new(f32::NAN, 0.), safe.size),
        ] {
            assert_eq!(reveal_delta(invalid, safe), None);
            assert_eq!(reveal_delta(safe, invalid), None);
        }
    }
}
