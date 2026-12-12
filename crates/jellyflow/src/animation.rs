//! Headless visual layout motion interpolation (`LayoutAnimator`).
//!
//! Interpolates rendered node positions across layout reflows, mindmap branch collapses, or
//! sibling reorders without mutating authoritative document coordinates or Undo history.

use std::collections::BTreeMap;

use rustc_hash::FxHashMap;

use crate::geometry::{CanvasPoint, CanvasSize};
use crate::ids::NodeId;
use crate::store::GraphSource;
use crate::view::CanvasView;

const DEFAULT_LAYOUT_DURATION_SECS: f32 = 0.22;
const MIN_ANIMATE_DISTANCE_CANVAS: f32 = 0.5;

/// Snapshot of visual node positions and explicit/measured sizes captured before a layout reflow.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutSnapshot {
    pub positions: FxHashMap<NodeId, CanvasPoint>,
    pub sizes: FxHashMap<NodeId, CanvasSize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct NodeMotion {
    from: CanvasPoint,
    to: CanvasPoint,
    elapsed: f32,
    duration: f32,
}

impl NodeMotion {
    fn progress(&self) -> f32 {
        if self.duration <= 0.0 {
            1.0
        } else {
            (self.elapsed / self.duration).clamp(0.0, 1.0)
        }
    }

    fn current(&self) -> CanvasPoint {
        let t = ease_out_cubic(self.progress());
        self.from.lerp(self.to, t)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SizeMotion {
    from: CanvasSize,
    to: CanvasSize,
    elapsed: f32,
    duration: f32,
}

impl SizeMotion {
    fn progress(&self) -> f32 {
        if self.duration <= 0.0 {
            1.0
        } else {
            (self.elapsed / self.duration).clamp(0.0, 1.0)
        }
    }

    fn current(&self) -> CanvasSize {
        let t = ease_out_cubic(self.progress());
        CanvasSize::new(
            self.from.width + (self.to.width - self.from.width) * t,
            self.from.height + (self.to.height - self.from.height) * t,
        )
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
    active: FxHashMap<NodeId, NodeMotion>,
    active_sizes: FxHashMap<NodeId, SizeMotion>,
}

impl Default for LayoutAnimator {
    fn default() -> Self {
        Self::new(DEFAULT_LAYOUT_DURATION_SECS)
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
            active: FxHashMap::default(),
            active_sizes: FxHashMap::default(),
        }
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
        source.for_each_node(&mut |node| {
            positions.insert(node.id, self.visual_pos(node.id, node.pos));
            if let Some(sz) = node
                .sizing
                .explicit_size()
                .or_else(|| view.and_then(|v| v.node_size(node.id)))
            {
                sizes.insert(node.id, self.visual_size(node.id, sz));
            }
        });
        LayoutSnapshot { positions, sizes }
    }

    /// Starts smooth visual transitions for every node whose position in `source` moved relative
    /// to `before`.
    pub fn animate_from_snapshot<S: GraphSource + ?Sized>(
        &mut self,
        before: &FxHashMap<NodeId, CanvasPoint>,
        source: &S,
    ) -> bool {
        if self.reduce_motion || !self.duration_secs.is_finite() || self.duration_secs <= 0.0 {
            self.clear();
            return false;
        }
        let mut started = false;
        source.for_each_node(&mut |node| {
            if let Some(&prev) = before.get(&node.id) {
                started |= self.animate_node(node.id, prev, node.pos);
            }
        });
        // Prune motions for deleted nodes.
        self.active.retain(|id, _| source.node(*id).is_some());
        started
    }

    /// Starts smooth visual transitions for both node positions and explicit container/node sizes
    /// relative to `before`.
    pub fn animate_from_layout_snapshot<S: GraphSource + ?Sized>(
        &mut self,
        before: &LayoutSnapshot,
        source: &S,
    ) -> bool {
        if self.reduce_motion || !self.duration_secs.is_finite() || self.duration_secs <= 0.0 {
            self.clear();
            return false;
        }
        let mut started = self.animate_from_snapshot(&before.positions, source);
        source.for_each_node(&mut |node| {
            if let Some(&prev_size) = before.sizes.get(&node.id)
                && let Some(target_size) = node.sizing.explicit_size()
            {
                started |= self.animate_size(node.id, prev_size, target_size);
            }
        });
        self.active_sizes.retain(|id, _| source.node(*id).is_some());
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

    /// Starts or retargets an animation for a single node from `from` to `to`.
    pub fn animate_node(&mut self, node: NodeId, from: CanvasPoint, to: CanvasPoint) -> bool {
        if self.reduce_motion
            || !from.is_finite()
            || !to.is_finite()
            || !self.duration_secs.is_finite()
            || self.duration_secs <= 0.0
        {
            self.active.remove(&node);
            return false;
        }
        let start = self.active.get(&node).map_or(from, NodeMotion::current);
        if start.distance_to(to) < MIN_ANIMATE_DISTANCE_CANVAS {
            self.active.remove(&node);
            return false;
        }
        self.active.insert(
            node,
            NodeMotion {
                from: start,
                to,
                elapsed: 0.0,
                duration: self.duration_secs,
            },
        );
        true
    }

    /// Starts or retargets a visual size transition for a single node/frame from `from` to `to`.
    pub fn animate_size(&mut self, node: NodeId, from: CanvasSize, to: CanvasSize) -> bool {
        if self.reduce_motion
            || !from.is_positive_finite()
            || !to.is_positive_finite()
            || !self.duration_secs.is_finite()
            || self.duration_secs <= 0.0
        {
            self.active_sizes.remove(&node);
            return false;
        }
        let start = self
            .active_sizes
            .get(&node)
            .map_or(from, SizeMotion::current);
        if (start.width - to.width).abs() < MIN_ANIMATE_DISTANCE_CANVAS
            && (start.height - to.height).abs() < MIN_ANIMATE_DISTANCE_CANVAS
        {
            self.active_sizes.remove(&node);
            return false;
        }
        self.active_sizes.insert(
            node,
            SizeMotion {
                from: start,
                to,
                elapsed: 0.0,
                duration: self.duration_secs,
            },
        );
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
        self.active.retain(|_, motion| {
            motion.elapsed += dt_secs;
            motion.elapsed < motion.duration
        });
        self.active_sizes.retain(|_, motion| {
            motion.elapsed += dt_secs;
            motion.elapsed < motion.duration
        });
        true
    }

    /// Returns the animated visual position for `node`, falling back to `canonical_pos`.
    #[must_use]
    pub fn visual_pos(&self, node: NodeId, canonical_pos: CanvasPoint) -> CanvasPoint {
        self.active
            .get(&node)
            .map_or(canonical_pos, NodeMotion::current)
    }

    /// Returns the animated visual size for `node`, falling back to `canonical_size`.
    #[must_use]
    pub fn visual_size(&self, node: NodeId, canonical_size: CanvasSize) -> CanvasSize {
        self.active_sizes
            .get(&node)
            .map_or(canonical_size, SizeMotion::current)
    }

    /// Projects active interpolated visual positions into a deterministic map for scene planning.
    #[must_use]
    pub fn visual_overrides(&self) -> BTreeMap<NodeId, CanvasPoint> {
        let mut out = BTreeMap::new();
        for (&id, motion) in &self.active {
            out.insert(id, motion.current());
        }
        out
    }

    /// Projects active interpolated visual sizes into a deterministic map for scene planning.
    #[must_use]
    pub fn size_overrides(&self) -> BTreeMap<NodeId, CanvasSize> {
        let mut out = BTreeMap::new();
        for (&id, motion) in &self.active_sizes {
            out.insert(id, motion.current());
        }
        out
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}
