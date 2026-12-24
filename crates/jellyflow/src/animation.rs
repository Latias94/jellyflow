//! Headless visual layout motion interpolation (`LayoutAnimator`).
//!
//! Interpolates rendered node positions across layout reflows, mindmap branch collapses, or
//! sibling reorders without mutating authoritative document coordinates or Undo history.

use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::geometry::{CanvasPoint, CanvasSize};
use crate::ids::NodeId;
use crate::store::GraphSource;
use crate::view::CanvasView;

const DEFAULT_LAYOUT_DURATION_SECS: f32 = 0.22;
const MIN_ANIMATE_DISTANCE_CANVAS: f64 = 0.5;
const MAX_SPRING_DURATION_SECS: f64 = 2.0;

/// Snapshot of visual node positions and explicit/measured sizes captured before a layout reflow.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutSnapshot {
    pub positions: FxHashMap<NodeId, CanvasPoint>,
    pub sizes: FxHashMap<NodeId, CanvasSize>,
    pub collapsed_containers: FxHashSet<NodeId>,
    document_key: Option<crate::DocumentKey>,
}

impl LayoutSnapshot {
    pub fn new(
        positions: FxHashMap<NodeId, CanvasPoint>,
        sizes: FxHashMap<NodeId, CanvasSize>,
    ) -> Self {
        Self {
            positions,
            sizes,
            collapsed_containers: Default::default(),
            document_key: None,
        }
    }

    #[must_use]
    pub fn with_document_key(mut self, document: crate::DocumentKey) -> Self {
        self.document_key = Some(document);
        self
    }

    #[must_use]
    pub const fn document_key(&self) -> Option<crate::DocumentKey> {
        self.document_key
    }
}

impl std::ops::Deref for LayoutSnapshot {
    type Target = FxHashMap<NodeId, CanvasPoint>;

    fn deref(&self) -> &Self::Target {
        &self.positions
    }
}

impl std::ops::DerefMut for LayoutSnapshot {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.positions
    }
}

/// Positions from a stamped layout capture or a legacy, explicitly unbound position map.
pub trait LayoutPositionSource {
    fn positions(&self) -> &FxHashMap<NodeId, CanvasPoint>;
    fn document_key(&self) -> Option<crate::DocumentKey> {
        None
    }
}

impl LayoutPositionSource for LayoutSnapshot {
    fn positions(&self) -> &FxHashMap<NodeId, CanvasPoint> {
        &self.positions
    }
    fn document_key(&self) -> Option<crate::DocumentKey> {
        self.document_key
    }
}

impl LayoutPositionSource for FxHashMap<NodeId, CanvasPoint> {
    fn positions(&self) -> &FxHashMap<NodeId, CanvasPoint> {
        self
    }
}

/// Timing model for node positions and sizes.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum LayoutMotionCurve {
    Spring {
        response_secs: f32,
        damping_ratio: f32,
    },
    EaseOutCubic,
}

impl LayoutMotionCurve {
    pub(crate) fn is_instant(self) -> bool {
        matches!(self, Self::Spring { response_secs, damping_ratio } if !(response_secs.is_finite() && response_secs > 0.0 && damping_ratio.is_finite() && damping_ratio > 0.0))
    }
}

impl Default for LayoutMotionCurve {
    fn default() -> Self {
        Self::Spring {
            response_secs: 0.20,
            damping_ratio: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum AnimationSource {
    #[default]
    Layout,
    DragPreview,
    DropSettle,
}

#[derive(Debug, Clone, Copy)]
struct Motion {
    top_left_anchored: bool,
    source: AnimationSource,
    curve: LayoutMotionCurve,
    start: [f64; 2],
    target: [f64; 2],
    current: [f64; 2],
    velocity: [f64; 2],
    elapsed: f64,
    duration: f64,
}

impl Motion {
    fn position(&self) -> CanvasPoint {
        CanvasPoint::new(self.current[0] as f32, self.current[1] as f32)
    }

    fn size(&self) -> CanvasSize {
        CanvasSize::new(self.current[0] as f32, self.current[1] as f32)
    }

    fn settled(&self, size: bool) -> bool {
        let dx = self.current[0] - self.target[0];
        let dy = self.current[1] - self.target[1];
        let close = if size {
            dx.abs() < 0.25 && dy.abs() < 0.25
        } else {
            dx.hypot(dy) < 0.25
        };
        close && self.velocity[0].hypot(self.velocity[1]) < 4.0
    }

    fn advance(&mut self, dt: f64, size: bool) -> bool {
        self.elapsed += dt;
        match self.curve {
            LayoutMotionCurve::EaseOutCubic => {
                if self.elapsed >= self.duration {
                    return false;
                }
                let remaining = 1.0 - self.elapsed / self.duration;
                for i in 0..2 {
                    let delta = self.start[i] - self.target[i];
                    self.current[i] = self.target[i] + delta * remaining.powi(3);
                    self.velocity[i] = -3.0 * delta * remaining.powi(2) / self.duration;
                }
                true
            }
            LayoutMotionCurve::Spring {
                response_secs,
                damping_ratio,
            } => {
                if self.elapsed >= MAX_SPRING_DURATION_SECS {
                    return false;
                }
                let omega = std::f64::consts::TAU / f64::from(response_secs.clamp(0.01, 5.0));
                let damping = f64::from(damping_ratio.clamp(0.15, 4.0));
                let response = crate::motion::DampedSpringResponse::spring(dt, omega, damping);
                for i in 0..2 {
                    let previous = self.current[i];
                    let target = self.target[i];
                    let (error, speed) = response.sample(previous - target, self.velocity[i]);
                    let next = target + error;
                    if !next.is_finite() || !speed.is_finite() || next.abs() > f64::from(f32::MAX) {
                        return false;
                    }
                    // A retarget can inherit enough speed to cross even a critically damped goal.
                    self.current[i] = if size {
                        let floor = f64::from(f32::MIN_POSITIVE);
                        next.clamp(
                            previous.min(target).max(floor),
                            previous.max(target).max(floor),
                        )
                    } else {
                        next
                    };
                    self.velocity[i] = if self.current[i] == next { speed } else { 0.0 };
                }
                !self.settled(size)
            }
        }
    }
}

/// Deterministic, caller-driven interpolator for visual node layout transitions (both positions
/// and container/fixed-size frame dimensions).
///
/// Driven exclusively by `dt_secs` via [`Self::advance`] (no wall-clock dependency; WASM-safe).
#[derive(Debug, Clone)]
pub struct LayoutAnimator {
    pub duration_secs: f32,
    pub reduce_motion: bool,
    pub curve: LayoutMotionCurve,
    active: FxHashMap<NodeId, Motion>,
    active_sizes: FxHashMap<NodeId, Motion>,
}

impl Default for LayoutAnimator {
    fn default() -> Self {
        Self::new(DEFAULT_LAYOUT_DURATION_SECS).with_curve(LayoutMotionCurve::default())
    }
}

impl LayoutAnimator {
    #[must_use]
    pub fn new(duration_secs: f32) -> Self {
        Self {
            duration_secs: if duration_secs.is_finite() && duration_secs >= 0.0 {
                duration_secs
            } else {
                DEFAULT_LAYOUT_DURATION_SECS
            },
            reduce_motion: false,
            curve: LayoutMotionCurve::EaseOutCubic,
            active: FxHashMap::default(),
            active_sizes: FxHashMap::default(),
        }
    }

    #[must_use]
    pub fn with_curve(mut self, curve: LayoutMotionCurve) -> Self {
        self.curve = curve;
        self
    }

    pub fn cancel_source(&mut self, source: AnimationSource) {
        self.active.retain(|_, m| m.source != source);
        self.active_sizes.retain(|_, m| m.source != source);
    }

    #[must_use]
    pub fn has_active_source(&self, source: AnimationSource) -> bool {
        self.active
            .values()
            .chain(self.active_sizes.values())
            .any(|m| m.source == source)
    }

    pub fn prune_missing<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.active.retain(|id, _| source.node(*id).is_some());
        self.active_sizes.retain(|id, _| source.node(*id).is_some());
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.active.is_empty() || !self.active_sizes.is_empty()
    }

    /// Iterates over the nodes with active position or size overrides.
    pub fn visual_node_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.active
            .keys()
            .chain(
                self.active_sizes
                    .keys()
                    .filter(|id| !self.active.contains_key(*id)),
            )
            .copied()
    }

    /// Tests whether a node has an active position or size override.
    #[must_use]
    pub fn has_node_override(&self, node: NodeId) -> bool {
        self.active.contains_key(&node) || self.active_sizes.contains_key(&node)
    }

    /// Tests whether a node has an active position override.
    #[must_use]
    pub(crate) fn has_pos_override(&self, node: NodeId) -> bool {
        self.active.contains_key(&node)
    }

    /// Tests whether a node has an active size override.
    #[must_use]
    pub(crate) fn has_size_override(&self, node: NodeId) -> bool {
        self.active_sizes.contains_key(&node)
    }

    #[must_use]
    pub fn active_count(&self) -> usize {
        if self.active_sizes.is_empty() {
            return self.active.len();
        }
        self.visual_node_ids().count()
    }

    pub fn clear(&mut self) {
        self.active.clear();
        self.active_sizes.clear();
    }

    pub fn cancel_node(&mut self, node: NodeId) -> bool {
        let pos = self.active.remove(&node).is_some();
        let size = self.active_sizes.remove(&node).is_some();
        pos || size
    }

    /// Captures current node positions from `source` (respecting any already-in-flight visual
    /// animation so consecutive reflows retarget smoothly without teleporting).
    #[must_use]
    pub fn capture_positions<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> FxHashMap<NodeId, CanvasPoint> {
        let mut out = FxHashMap::default();
        source.for_each_node(&mut |node| {
            let current = self.visual_pos(node.id, node.pos);
            out.insert(node.id, current);
        });
        out
    }

    /// Captures current visual positions and explicit/measured sizes from `source` (and optional
    /// `view`) so container frames and nodes smoothly interpolate across layout reflows.
    #[must_use]
    pub fn capture_snapshot<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: Option<&CanvasView>,
    ) -> LayoutSnapshot {
        let mut positions = FxHashMap::default();
        let mut sizes = FxHashMap::default();
        let mut collapsed_containers = FxHashSet::default();
        source.for_each_node(&mut |node| {
            positions.insert(node.id, self.visual_pos(node.id, node.pos));
            if view.map_or(node.container_collapsed, |v| {
                v.is_container_collapsed(node.id)
            }) {
                collapsed_containers.insert(node.id);
            }
            if let Some(sz) = view
                .and_then(|v| v.node_rect(source, node.id).map(|rect| rect.size))
                .or_else(|| node.sizing.explicit_size())
            {
                sizes.insert(node.id, self.visual_size(node.id, sz));
            }
        });
        LayoutSnapshot {
            positions,
            sizes,
            collapsed_containers,
            document_key: Some(source.document_key()),
        }
    }

    /// Starts smooth visual transitions for every node whose position in `source` moved relative
    /// to `before`.
    pub fn animate_from_snapshot<S: GraphSource + ?Sized, B: LayoutPositionSource + ?Sized>(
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
        if self.reduce_motion || !self.duration_secs.is_finite() || self.duration_secs <= 0.0 {
            self.clear();
            return false;
        }
        let mut started = false;
        source.for_each_node(&mut |node| {
            if let Some(&prev) = before.positions().get(&node.id) {
                started |= self.animate_node(node.id, prev, node.pos);
            }
        });
        self.prune_missing(source);
        started
    }

    /// Starts smooth visual transitions for both node positions and explicit container/node sizes
    /// relative to `before`.
    pub fn animate_from_layout_snapshot<S: GraphSource + ?Sized>(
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
        if self.reduce_motion || !self.duration_secs.is_finite() || self.duration_secs <= 0.0 {
            self.clear();
            return false;
        }
        let mut started = self.animate_from_snapshot(before, source);
        source.for_each_node(&mut |node| {
            if let Some(&prev_size) = before.sizes.get(&node.id)
                && let Some(target_size) = node.sizing.explicit_size()
            {
                started |= self.animate_size(node.id, prev_size, target_size);
            }
        });
        started
    }

    /// Animates newly visible nodes from a shared canvas-space anchor to their target positions.
    pub fn animate_spawn_from(
        &mut self,
        anchor: CanvasPoint,
        nodes: impl IntoIterator<Item = (NodeId, CanvasPoint)>,
    ) -> bool {
        if self.reduce_motion || !self.duration_secs.is_finite() || self.duration_secs <= 0.0 {
            self.clear();
            return false;
        }
        let mut started = false;
        for (node, target) in nodes {
            self.cancel_node(node);
            started |= self.animate_node(node, anchor, target);
        }
        started
    }

    /// Starts or retargets a layout motion, retaining the in-flight state.
    pub fn animate_node(&mut self, node: NodeId, from: CanvasPoint, to: CanvasPoint) -> bool {
        self.animate_node_with_source(node, from, to, AnimationSource::Layout)
    }

    pub fn animate_node_with_source(
        &mut self,
        node: NodeId,
        from: CanvasPoint,
        to: CanvasPoint,
        source: AnimationSource,
    ) -> bool {
        if !from.is_finite() || !to.is_finite() {
            self.active.remove(&node);
            return false;
        }
        self.retarget(
            node,
            [from.x, from.y],
            [to.x, to.y],
            source,
            false,
            self.curve,
        )
    }

    pub(crate) fn animate_drop(
        &mut self,
        node: NodeId,
        from: CanvasPoint,
        to: CanvasPoint,
        curve: LayoutMotionCurve,
    ) {
        self.active.remove(&node);
        if from.is_finite() && to.is_finite() {
            self.retarget(
                node,
                [from.x, from.y],
                [to.x, to.y],
                AnimationSource::DropSettle,
                false,
                curve,
            );
        }
    }

    pub(crate) fn drop_position(&self, node: NodeId) -> Option<CanvasPoint> {
        self.active
            .get(&node)
            .filter(|m| m.source == AnimationSource::DropSettle)
            .map(Motion::position)
    }

    /// The position channel tracks the expanded anchor throughout a fold. Both directions
    /// resolve size against the same top-left, including the first frame of a reversal.
    pub(crate) fn animate_fold_size(
        &mut self,
        id: NodeId,
        from: CanvasSize,
        to: CanvasSize,
        curve: LayoutMotionCurve,
    ) -> bool {
        let curve = match curve {
            LayoutMotionCurve::Spring {
                response_secs,
                damping_ratio,
            } if damping_ratio.is_finite() && damping_ratio > 0.0 => LayoutMotionCurve::Spring {
                response_secs,
                damping_ratio: damping_ratio.max(1.0),
            },
            _ => curve,
        };
        let active = self.retarget(
            id,
            [from.width, from.height],
            [to.width, to.height],
            AnimationSource::Layout,
            true,
            curve,
        );
        if let Some(motion) = self.active_sizes.get_mut(&id) {
            motion.top_left_anchored = true;
        }
        active
    }

    pub(crate) fn folding(&self, node: NodeId) -> bool {
        self.active_sizes
            .get(&node)
            .is_some_and(|motion| motion.top_left_anchored)
    }

    pub fn animate_size(&mut self, node: NodeId, from: CanvasSize, to: CanvasSize) -> bool {
        self.animate_size_with_source(node, from, to, AnimationSource::Layout)
    }

    pub fn animate_size_with_source(
        &mut self,
        node: NodeId,
        from: CanvasSize,
        to: CanvasSize,
        source: AnimationSource,
    ) -> bool {
        self.retarget(
            node,
            [from.width, from.height],
            [to.width, to.height],
            source,
            true,
            self.curve,
        )
    }

    fn retarget(
        &mut self,
        node: NodeId,
        from: [f32; 2],
        to: [f32; 2],
        source: AnimationSource,
        size: bool,
        curve: LayoutMotionCurve,
    ) -> bool {
        let motions = if size {
            if !CanvasSize::new(from[0], from[1]).is_positive_finite()
                || !CanvasSize::new(to[0], to[1]).is_positive_finite()
            {
                self.active_sizes.remove(&node);
                return false;
            }
            &mut self.active_sizes
        } else {
            &mut self.active
        };
        if self.reduce_motion
            || !self.duration_secs.is_finite()
            || self.duration_secs <= 0.0
            || curve.is_instant()
        {
            motions.remove(&node);
            return false;
        }
        let target = to.map(f64::from);
        let previous = motions.get(&node);
        // Repeated layout passes can submit the same goal on every frame.
        if matches!(curve, LayoutMotionCurve::Spring { .. })
            && previous
                .is_some_and(|m| m.source == source && m.curve == curve && m.target == target)
        {
            return true;
        }
        let start = previous.map_or(from.map(f64::from), |m| m.current);
        let motion = Motion {
            top_left_anchored: false,
            source,
            curve,
            start,
            target,
            current: start,
            velocity: previous.map_or([0.0; 2], |m| m.velocity),
            elapsed: 0.0,
            duration: f64::from(self.duration_secs),
        };
        let skip = match curve {
            LayoutMotionCurve::Spring { .. } => motion.settled(size),
            LayoutMotionCurve::EaseOutCubic => {
                let dx = (start[0] - target[0]).abs();
                let dy = (start[1] - target[1]).abs();
                let distance = if size { dx.max(dy) } else { dx.hypot(dy) };
                distance < MIN_ANIMATE_DISTANCE_CANVAS
            }
        };
        if skip {
            motions.remove(&node);
            return false;
        }
        motions.insert(node, motion);
        true
    }

    /// Advances all active transitions by `dt_secs`. Returns `true` if any visual state changed.
    pub fn advance(&mut self, dt_secs: f32) -> bool {
        if !self.is_active() || !dt_secs.is_finite() || dt_secs <= 0.0 {
            return false;
        }
        if self.reduce_motion {
            self.clear();
            return true;
        }
        self.active
            .retain(|_, motion| motion.advance(f64::from(dt_secs), false));
        self.active_sizes
            .retain(|_, motion| motion.advance(f64::from(dt_secs), true));
        true
    }

    /// Returns the animated visual position for `node`, falling back to `canonical_pos`.
    #[must_use]
    pub fn visual_pos(&self, node: NodeId, canonical_pos: CanvasPoint) -> CanvasPoint {
        self.active
            .get(&node)
            .map_or(canonical_pos, Motion::position)
    }

    /// Returns the animated visual size for `node`, falling back to `canonical_size`.
    #[must_use]
    pub fn visual_size(&self, node: NodeId, canonical_size: CanvasSize) -> CanvasSize {
        self.active_sizes
            .get(&node)
            .map_or(canonical_size, Motion::size)
    }

    pub(crate) fn positions(
        &self,
        excluded: Option<AnimationSource>,
    ) -> impl Iterator<Item = (NodeId, CanvasPoint)> + '_ {
        self.active
            .iter()
            .filter(move |(_, m)| Some(m.source) != excluded)
            .map(|(&id, m)| (id, m.position()))
    }
    pub(crate) fn sizes(&self) -> impl Iterator<Item = (NodeId, CanvasSize)> + '_ {
        self.active_sizes.iter().map(|(&id, m)| (id, m.size()))
    }
    /// Projects active interpolated visual positions into a deterministic map for scene planning.
    #[must_use]
    pub fn visual_overrides(&self) -> BTreeMap<NodeId, CanvasPoint> {
        let mut out = BTreeMap::new();
        for (&id, motion) in &self.active {
            out.insert(id, motion.position());
        }
        out
    }

    /// Current positions for drop probes that must ignore speculative movement.
    #[must_use]
    pub fn visual_overrides_excluding(
        &self,
        excluded: AnimationSource,
    ) -> BTreeMap<NodeId, CanvasPoint> {
        self.active
            .iter()
            .filter(|(_, m)| m.source != excluded)
            .map(|(&id, m)| (id, m.position()))
            .collect()
    }

    /// Projects active interpolated visual sizes into a deterministic map for scene planning.
    #[must_use]
    pub fn size_overrides(&self) -> BTreeMap<NodeId, CanvasSize> {
        let mut out = BTreeMap::new();
        for (&id, motion) in &self.active_sizes {
            out.insert(id, motion.size());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_fold_dimensions_clear_active_size() {
        let mut animator = LayoutAnimator::default();
        let id = NodeId::from_u64(1);
        let small = CanvasSize::new(80., 30.);
        let large = CanvasSize::new(200., 150.);
        for invalid in [f32::NAN, f32::INFINITY, 0., -1.] {
            for (from, to) in [
                (CanvasSize::new(invalid, 30.), large),
                (small, CanvasSize::new(200., invalid)),
            ] {
                assert!(animator.animate_fold_size(id, small, large, animator.curve));
                assert!(!animator.animate_fold_size(id, from, to, animator.curve));
                assert!(!animator.is_active());
            }
        }
    }

    #[test]
    fn spring_retarget_retains_both_state_components_and_settles_only_at_low_speed() {
        let mut animator = LayoutAnimator::default();
        let id = NodeId::from_u64(1);
        let start = CanvasPoint::default();
        let end = CanvasPoint::new(80.0, 130.0);
        animator.animate_node(id, start, end);
        animator.animate_size(
            id,
            CanvasSize::new(120.0, 60.0),
            CanvasSize::new(20.0, 150.0),
        );
        animator.advance(0.05);
        let position = animator.active[&id];
        let size = animator.active_sizes[&id];
        // Even an exact match on position still has momentum.
        assert!(animator.animate_node(id, start, position.position()));
        assert!(animator.animate_size(id, size.size(), CanvasSize::new(10.0, 180.0)));
        for (before, after) in [
            (position, animator.active[&id]),
            (size, animator.active_sizes[&id]),
        ] {
            assert_eq!(before.current, after.current);
            assert_eq!(before.velocity, after.velocity);
            assert!(after.velocity[0].abs() > 4.0 && after.velocity[1].abs() > 4.0);
        }
        animator.advance(2.0);
        assert!(!animator.is_active());
    }
}
