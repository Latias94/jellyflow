use std::cmp::Ordering;
use std::collections::BTreeMap;

use rustc_hash::FxHashSet;

use crate::geometry::{
    CanvasPoint, CanvasRect, CanvasSize, ViewDelta, ViewPoint, ViewRect, ViewSize,
};
use crate::ids::NodeId;
use crate::model::NodeExtent;
use crate::profile::GestureSettings;
use crate::store::{GraphSource, container_is_growable, effective_min_len};
use crate::view::CanvasView;

use super::container_fit::position_in_rect;
use super::{AlignmentAxis, AlignmentGuide, ResizeHandle, SpacingGuide};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct AlignmentSnapLocks {
    pub x: Option<AxisSnapLock>,
    pub y: Option<AxisSnapLock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AxisSnapLock {
    pub moving: NodeId,
    pub candidate: NodeId,
    pub moving_feature: usize,
    pub candidate_feature: usize,
}

pub(super) fn auto_pan_velocity(
    pointer: ViewPoint,
    viewport: ViewSize,
    config: GestureSettings,
    safe_insets: crate::ViewInsets,
) -> ViewDelta {
    let Some(safe) = crate::ViewportMetrics::new(Default::default(), viewport, safe_insets)
        .effective_safe_view_rect()
    else {
        return ViewDelta::default();
    };
    let viewport = safe.size;
    let pointer = ViewPoint::new(pointer.x - safe.origin.x, pointer.y - safe.origin.y);
    if !pointer.is_finite()
        || !viewport.is_positive_finite()
        || !config.auto_pan_band_px.is_finite()
        || config.auto_pan_band_px <= 0.0
        || !config.auto_pan_speed_px_per_sec.is_finite()
        || config.auto_pan_speed_px_per_sec <= 0.0
    {
        return ViewDelta::default();
    }
    let band_x = config.auto_pan_band_px.min(viewport.width * 0.5);
    let band_y = config.auto_pan_band_px.min(viewport.height * 0.5);
    if band_x <= 0.0 || band_y <= 0.0 {
        return ViewDelta::default();
    }
    let speed = config.auto_pan_speed_px_per_sec;
    let vx = if pointer.x < band_x {
        ((band_x - pointer.x) / band_x).clamp(0.0, 1.0).powi(2) * speed
    } else if pointer.x > viewport.width - band_x {
        -((pointer.x - (viewport.width - band_x)) / band_x)
            .clamp(0.0, 1.0)
            .powi(2)
            * speed
    } else {
        0.0
    };
    let vy = if pointer.y < band_y {
        ((band_y - pointer.y) / band_y).clamp(0.0, 1.0).powi(2) * speed
    } else if pointer.y > viewport.height - band_y {
        -((pointer.y - (viewport.height - band_y)) / band_y)
            .clamp(0.0, 1.0)
            .powi(2)
            * speed
    } else {
        0.0
    };
    let factor = speed / vx.hypot(vy).max(speed);
    ViewDelta::new(vx * factor, vy * factor)
}

/// Finds a common translation for all moved nodes, or `None` for incompatible candidate extents.
pub(super) fn clamp_drag_delta_to_extents<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    origins: &[(NodeId, CanvasPoint)],
    moving: &FxHashSet<NodeId>,
    containers: &crate::FxHashMap<NodeId, Option<NodeId>>,
    delta: CanvasPoint,
) -> Option<CanvasPoint> {
    let mut x = AxisLimits::unbounded();
    let mut y = AxisLimits::unbounded();
    for &(id, _) in origins {
        let Some(node) = source.node(id) else {
            continue;
        };
        let container = containers.get(&id).copied().unwrap_or(node.container);
        let extent = match node.extent {
            NodeExtent::Unbounded => None,
            NodeExtent::Rect(bounds) => Some(bounds),
            NodeExtent::Container => container
                .filter(|id| {
                    !moving.contains(id)
                        && !(node.expand_container
                            && container_is_growable(source, view, &source.policy(), *id))
                })
                .and_then(|id| view.node_rect(source, id)),
        };
        if let (Some(bounds), Some(rect)) = (
            extent.filter(|r| r.is_positive_finite()),
            view.node_rect(source, id),
        ) {
            x.intersect(bounds.left() - rect.left(), bounds.right() - rect.right());
            y.intersect(bounds.top() - rect.top(), bounds.bottom() - rect.bottom());
        }
    }
    Some(CanvasPoint::new(x.clamp(delta.x)?, y.clamp(delta.y)?))
}

#[derive(Clone, Copy)]
struct AxisLimits {
    min: f32,
    max: f32,
}

impl AxisLimits {
    const fn unbounded() -> Self {
        Self {
            min: f32::NEG_INFINITY,
            max: f32::INFINITY,
        }
    }

    fn intersect(&mut self, min: f32, max: f32) {
        if min.is_finite() && max.is_finite() {
            self.min = self.min.max(min);
            self.max = self.max.min(max.max(min));
        }
    }

    fn clamp(self, delta: f32) -> Option<f32> {
        (delta.is_finite() && self.min <= self.max).then(|| delta.clamp(self.min, self.max))
    }
}

#[derive(Debug, Default, Clone)]
pub(super) struct DragSnapScratch {
    pub origins: Vec<(NodeId, CanvasPoint)>,
    pub guides: Vec<AlignmentGuide>,
    pub spacing: Vec<SpacingGuide>,
    moving_set: FxHashSet<NodeId>,
    ids: Vec<NodeId>,
    neighbors: Vec<(NodeId, CanvasRect)>,
    ranges: Vec<(f32, f32)>,
}
pub(super) fn snap_drag_delta_with_config<S: GraphSource + ?Sized>(
    config: GestureSettings,
    source: &S,
    view: &CanvasView,
    viewport_size: ViewSize,
    scratch: &mut DragSnapScratch,
    raw_delta: CanvasPoint,
    locks: AlignmentSnapLocks,
) -> (
    CanvasPoint,
    Vec<AlignmentGuide>,
    Vec<SpacingGuide>,
    AlignmentSnapLocks,
) {
    let mut delta = raw_delta;
    let DragSnapScratch {
        origins,
        guides,
        spacing: spacing_guides,
        moving_set,
        ids,
        neighbors,
        ranges,
    } = scratch;
    guides.clear();
    let previous: [Option<SpacingGuide>; 2] = [AlignmentAxis::Horizontal, AlignmentAxis::Vertical]
        .map(|axis| spacing_guides.iter().copied().find(|g| g.axis == axis));
    spacing_guides.clear();
    let mut x_aligned = false;
    let mut y_aligned = false;
    let mut next_locks = AlignmentSnapLocks::default();

    if let Some(tol_px) = config
        .alignment_snap_px
        .filter(|&t| t.is_finite() && t > 0.0)
    {
        let acquire = tol_px / view.viewport.zoom;
        let release = (tol_px * 1.5) / view.viewport.zoom;
        moving_set.clear();
        moving_set.extend(origins.iter().map(|(id, _)| *id));
        let moving: Option<NodeFeatures> = if origins.len() == 1 {
            node_features(source, view, origins[0].0, raw_delta)
        } else {
            let mut union: Option<CanvasRect> = None;
            for &(id, _) in origins.iter() {
                if let Some(rect) = view.node_rect(source, id) {
                    union = Some(match union {
                        Some(acc) => acc.union(rect).unwrap_or(acc),
                        None => rect,
                    });
                }
            }
            union.map(|rect| NodeFeatures {
                node: origins[0].0,
                x: axis_features(rect.origin.x + raw_delta.x, rect.size.width),
                y: axis_features(rect.origin.y + raw_delta.y, rect.size.height),
            })
        };

        if let Some(moving) = moving {
            let mut x_snap = locks
                .x
                .and_then(|lock| retained_axis_snap(source, view, moving, lock, true, release));
            let mut y_snap = locks
                .y
                .and_then(|lock| retained_axis_snap(source, view, moving, lock, false, release));
            let x_locked = x_snap.is_some();
            let y_locked = y_snap.is_some();

            visible_alignment_candidates_into(source, view, viewport_size, ids);
            neighbors.clear();
            neighbors.extend(
                ids.iter()
                    .copied()
                    .filter(|id| !moving_set.contains(id))
                    .filter_map(|id| Some((id, view.node_rect(source, id)?))),
            );
            for &(candidate_id, bounds) in neighbors.iter() {
                let cx = axis_features(bounds.origin.x, bounds.size.width);
                let cy = axis_features(bounds.origin.y, bounds.size.height);
                if !x_locked {
                    x_snap =
                        best_axis_snap(x_snap, moving.node, candidate_id, moving.x, cx, acquire);
                }
                if !y_locked {
                    y_snap =
                        best_axis_snap(y_snap, moving.node, candidate_id, moving.y, cy, acquire);
                }
            }

            if let Some(x) = x_snap {
                delta.x += x.adjustment;
                x_aligned = true;
                guides.push(AlignmentGuide {
                    axis: AlignmentAxis::Vertical,
                    coordinate: x.coordinate,
                });
                next_locks.x = Some(x.lock());
            }
            if let Some(y) = y_snap {
                delta.y += y.adjustment;
                y_aligned = true;
                guides.push(AlignmentGuide {
                    axis: AlignmentAxis::Horizontal,
                    coordinate: y.coordinate,
                });
                next_locks.y = Some(y.lock());
            }
            let size = CanvasSize::new(moving.x[2] - moving.x[0], moving.y[2] - moving.y[0]);
            for horizontal in [true, false] {
                if (horizontal && x_aligned) || (!horizontal && y_aligned) {
                    continue;
                }
                let origin = CanvasPoint::new(moving.x[0], moving.y[0]) + (delta - raw_delta);
                let bounds = CanvasRect::new(origin, size);
                if let Some((adjustment, guide)) = spacing_snap_into(
                    bounds,
                    neighbors,
                    horizontal,
                    acquire,
                    ranges,
                    previous[usize::from(!horizontal)],
                ) {
                    if horizontal {
                        delta.x += adjustment;
                        x_aligned = true;
                    } else {
                        delta.y += adjustment;
                        y_aligned = true;
                    }
                    spacing_guides.push(guide);
                }
            }
        }
    }

    if let Some(grid) = config.grid_snap
        && grid.is_positive_finite()
        && let Some((_, anchor)) = origins.first()
    {
        if !x_aligned {
            let snapped_x = ((anchor.x + delta.x) / grid.width).round() * grid.width;
            delta.x = snapped_x - anchor.x;
        }
        if !y_aligned {
            let snapped_y = ((anchor.y + delta.y) / grid.height).round() * grid.height;
            delta.y = snapped_y - anchor.y;
        }
    }

    (
        delta,
        std::mem::take(guides),
        std::mem::take(spacing_guides),
        next_locks,
    )
}

#[cfg(test)]
fn spacing_snap(
    moving: CanvasRect,
    neighbors: &mut [(NodeId, CanvasRect)],
    horizontal: bool,
    tolerance: f32,
) -> Option<(f32, SpacingGuide)> {
    spacing_snap_into(
        moving,
        neighbors,
        horizontal,
        tolerance,
        &mut Vec::new(),
        None,
    )
}
fn spacing_snap_into(
    moving: CanvasRect,
    neighbors: &mut [(NodeId, CanvasRect)],
    horizontal: bool,
    tolerance: f32,
    ranges: &mut Vec<(f32, f32)>,
    previous: Option<SpacingGuide>,
) -> Option<(f32, SpacingGuide)> {
    let coordinates = |rect: CanvasRect| {
        if horizontal {
            (rect.left(), rect.right(), rect.top(), rect.bottom())
        } else {
            (rect.top(), rect.bottom(), rect.left(), rect.right())
        }
    };
    let (near, far, cross_near, cross_far) = coordinates(moving);
    let cross = f32::midpoint(cross_near, cross_far);
    let axis = if horizontal {
        AlignmentAxis::Horizontal
    } else {
        AlignmentAxis::Vertical
    };
    let span = |start, end| {
        if horizontal {
            (CanvasPoint::new(start, cross), CanvasPoint::new(end, cross))
        } else {
            (CanvasPoint::new(cross, start), CanvasPoint::new(cross, end))
        }
    };
    neighbors.sort_unstable_by(|a, b| {
        coordinates(a.1)
            .0
            .total_cmp(&coordinates(b.1).0)
            .then(a.0.cmp(&b.0))
    });
    let overlapping = neighbors
        .iter()
        .map(|&(_, rect)| coordinates(rect))
        .filter(|&(_, _, top, bottom)| top < cross_far && bottom > cross_near)
        .map(|(start, end, _, _)| (start, end));
    let left = overlapping
        .clone()
        .filter(|&(_, end)| end <= near)
        .max_by(|candidate, other| candidate.1.total_cmp(&other.1));
    let right = overlapping.clone().find(|&(start, _)| start >= far);
    let mut best: Option<(f32, SpacingGuide)> = None;
    let mut locked = false;
    let mut consider = |delta: f32,
                        first: (CanvasPoint, CanvasPoint),
                        second: (CanvasPoint, CanvasPoint),
                        gap: f32| {
        let along = |p: CanvasPoint| if horizontal { p.x } else { p.y };
        let retained = previous.is_some_and(|g| {
            (along(g.span_a.0) - along(first.0)).abs() < 0.001
                && (along(g.span_b.1) - along(second.1)).abs() < 0.001
                && (g.gap - gap).abs() < 0.001
        });
        if delta.is_finite()
            && gap > 0.0
            && gap.is_finite()
            && delta.abs() <= tolerance * if retained { 1.5 } else { 1. }
            && (!locked || retained)
            && (retained
                || best
                    .as_ref()
                    .is_none_or(|(previous, _)| delta.abs() < previous.abs()))
        {
            locked = retained;
            best = Some((delta, SpacingGuide::new(axis, first, second, gap)));
        }
    };
    if let (Some((_, start)), Some((end, _))) = (left, right) {
        let gap = (end - start - (far - near)) * 0.5;
        let delta = start + gap - near;
        consider(
            delta,
            span(start, near + delta),
            span(far + delta, end),
            gap,
        );
    }
    ranges.clear();
    for (start, end) in overlapping {
        if let Some(last) = ranges.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            ranges.push((start, end));
        }
    }
    for pair in ranges.windows(2) {
        let (first, second) = (pair[0], pair[1]);
        let gap = second.0 - first.1;
        if second.1 <= near {
            let delta = second.1 + gap - near;
            consider(
                delta,
                span(first.1, second.0),
                span(second.1, near + delta),
                gap,
            );
        } else if first.0 >= far {
            let delta = first.0 - gap - far;
            consider(
                delta,
                span(far + delta, first.0),
                span(first.1, second.0),
                gap,
            );
        }
    }
    best
}

/// Computes a resized node's canvas rectangle, origin-preserving position, and active neighbor
/// alignment guides across all 8 resize handles (`TopLeft`, `Top`, `TopRight`, `Right`,
/// `BottomRight`, `Bottom`, `BottomLeft`, `Left`).
#[allow(clippy::too_many_arguments)]
pub(super) fn snap_resize_rect_with_config<S: GraphSource + ?Sized>(
    config: GestureSettings,
    source: &S,
    view: &CanvasView,
    viewport_size: ViewSize,
    node: NodeId,
    initial: CanvasRect,
    origin: (f32, f32),
    handle: ResizeHandle,
    dx: f32,
    dy: f32,
    centered: bool,
    previous: &[AlignmentGuide],
) -> (CanvasRect, CanvasPoint, Vec<AlignmentGuide>) {
    let mut resize =
        UniformResize::new(initial, handle, CanvasPoint::new(dx, dy), config, centered);
    if let Some(facts) = source.node(node) {
        resize.constrain(
            initial,
            facts.sizing,
            resize_extent(source, view, &facts, None),
        );
    }
    let (rect, guides) = snap_resize_bounds(
        config,
        source,
        view,
        viewport_size,
        |id| id == node,
        initial,
        handle,
        CanvasPoint::new(dx, dy),
        resize,
        previous,
    );
    (
        rect,
        position_in_rect(rect, origin),
        guides.into_iter().flatten().collect(),
    )
}

pub(super) fn min_resize_size(config: GestureSettings) -> CanvasSize {
    let size = config.min_node_size;
    let width = if size.width.is_finite() && size.width > 1.0 {
        size.width
    } else {
        120.0
    };
    let height = if size.height.is_finite() && size.height > 1.0 {
        size.height
    } else {
        64.0
    };
    CanvasSize::new(width, height)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn snap_resize_bounds<S: GraphSource + ?Sized>(
    config: GestureSettings,
    source: &S,
    view: &CanvasView,
    viewport_size: ViewSize,
    excluded: impl Fn(NodeId) -> bool,
    initial: CanvasRect,
    handle: ResizeHandle,
    delta: CanvasPoint,
    resize: UniformResize,
    previous: &[AlignmentGuide],
) -> (CanvasRect, [Option<AlignmentGuide>; 2]) {
    let [x_limits, y_limits] = resize.limits;
    let [min_w, min_h] = resize.minimum_lengths;
    let CanvasPoint { x: dx, y: dy } = delta;
    let left = initial.origin.x;
    let top = initial.origin.y;
    let right = initial.origin.x + initial.size.width;
    let bottom = initial.origin.y + initial.size.height;

    let moves_left = matches!(
        handle,
        ResizeHandle::TopLeft | ResizeHandle::Left | ResizeHandle::BottomLeft
    );
    let moves_right = matches!(
        handle,
        ResizeHandle::TopRight | ResizeHandle::Right | ResizeHandle::BottomRight
    );
    let moves_top = matches!(
        handle,
        ResizeHandle::TopLeft | ResizeHandle::Top | ResizeHandle::TopRight
    );
    let moves_bottom = matches!(
        handle,
        ResizeHandle::BottomLeft | ResizeHandle::Bottom | ResizeHandle::BottomRight
    );

    let raw_x = if moves_left {
        Some(left + dx)
    } else if moves_right {
        Some(right + dx)
    } else {
        None
    };
    let raw_y = if moves_top {
        Some(top + dy)
    } else if moves_bottom {
        Some(bottom + dy)
    } else {
        None
    };

    let mut snapped_x: Option<f32> = None;
    let mut snapped_y: Option<f32> = None;
    let mut guides: [Option<AlignmentGuide>; 2] = [None, None];

    if let Some(tol_px) = config
        .alignment_snap_px
        .filter(|&t| t.is_finite() && t > 0.0)
    {
        let tol = tol_px / view.viewport.zoom;
        let candidate_ids = visible_alignment_candidates(source, view, viewport_size);
        let mut best_x: Option<(f32, f32, NodeId)> = None;
        let mut best_y: Option<(f32, f32, NodeId)> = None;

        for candidate_id in candidate_ids {
            if excluded(candidate_id) {
                continue;
            }
            let Some(bounds) = view.node_rect(source, candidate_id) else {
                continue;
            };
            if let Some(edge_x) = raw_x {
                for cv in axis_features(bounds.origin.x, bounds.size.width) {
                    let valid_size = if moves_left {
                        right - cv >= min_w
                    } else {
                        cv - left >= min_w
                    };
                    if !valid_size {
                        continue;
                    }
                    let dist = (cv - edge_x).abs();
                    let retained = previous
                        .iter()
                        .any(|g| g.axis == AlignmentAxis::Vertical && g.coordinate == cv);
                    let dist = if retained { dist - tol * 1.5 } else { dist };
                    if dist <= (if retained { 0. } else { tol })
                        && best_x.is_none_or(|(bd, _, bid)| {
                            dist.total_cmp(&bd).then_with(|| candidate_id.cmp(&bid))
                                == Ordering::Less
                        })
                    {
                        best_x = Some((dist, cv, candidate_id));
                    }
                }
            }
            if let Some(edge_y) = raw_y {
                for cv in axis_features(bounds.origin.y, bounds.size.height) {
                    let valid_size = if moves_top {
                        bottom - cv >= min_h
                    } else {
                        cv - top >= min_h
                    };
                    if !valid_size {
                        continue;
                    }
                    let dist = (cv - edge_y).abs();
                    let retained = previous
                        .iter()
                        .any(|g| g.axis == AlignmentAxis::Horizontal && g.coordinate == cv);
                    let dist = if retained { dist - tol * 1.5 } else { dist };
                    if dist <= (if retained { 0. } else { tol })
                        && best_y.is_none_or(|(bd, _, bid)| {
                            dist.total_cmp(&bd).then_with(|| candidate_id.cmp(&bid))
                                == Ordering::Less
                        })
                    {
                        best_y = Some((dist, cv, candidate_id));
                    }
                }
            }
        }

        if let Some((_, coord, _)) = best_x {
            snapped_x = Some(coord);
            guides[0] = Some(AlignmentGuide {
                axis: AlignmentAxis::Vertical,
                coordinate: coord,
            });
        }
        if let Some((_, coord, _)) = best_y {
            snapped_y = Some(coord);
            guides[1] = Some(AlignmentGuide {
                axis: AlignmentAxis::Horizontal,
                coordinate: coord,
            });
        }
    }

    let grid_x = |v: f32| match config.grid_snap {
        Some(g) if g.is_positive_finite() => (v / g.width).round() * g.width,
        _ => v,
    };
    let grid_y = |v: f32| match config.grid_snap {
        Some(g) if g.is_positive_finite() => (v / g.height).round() * g.height,
        _ => v,
    };

    let axis = |start: f32,
                len: f32,
                negative: bool,
                raw: Option<f32>,
                limits: AxisLimits,
                minimum: f32| {
        let Some(coord) = raw else {
            return (start, len);
        };
        let movement = if negative {
            start - coord
        } else {
            coord - (start + len)
        };
        let wanted = len + movement * if resize.centered { 2. } else { 1. };
        let bounds = AxisLimits {
            min: if limits.min > minimum / len {
                limits.min * len
            } else {
                minimum
            },
            max: limits.max * len,
        };
        let size = bounds.clamp(wanted).unwrap_or(len);
        let shift = if resize.centered {
            0.5
        } else {
            f32::from(negative)
        };
        (start + (len - size) * shift, size)
    };
    let (x, w) = axis(
        left,
        initial.size.width,
        moves_left,
        snapped_x.or_else(|| raw_x.map(grid_x)),
        x_limits,
        min_w,
    );
    let (y, h) = axis(
        top,
        initial.size.height,
        moves_top,
        snapped_y.or_else(|| raw_y.map(grid_y)),
        y_limits,
        min_h,
    );
    for slot in &mut guides {
        if let Some(g) = *slot {
            let edge = match g.axis {
                AlignmentAxis::Vertical => {
                    if moves_left {
                        x
                    } else {
                        x + w
                    }
                }
                AlignmentAxis::Horizontal => {
                    if moves_top {
                        y
                    } else {
                        y + h
                    }
                }
            };
            if (edge - g.coordinate).abs() >= 0.001 {
                *slot = None;
            }
        }
    }
    (
        CanvasRect::new(CanvasPoint::new(x, y), CanvasSize::new(w, h)),
        guides,
    )
}

fn visible_alignment_candidates<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    viewport_size: ViewSize,
) -> Vec<NodeId> {
    let mut all = Vec::new();
    visible_alignment_candidates_into(source, view, viewport_size, &mut all);
    all
}
fn visible_alignment_candidates_into<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    viewport_size: ViewSize,
    all: &mut Vec<NodeId>,
) {
    all.clear();
    if viewport_size.is_positive_finite() {
        view.visible_nodes_into(
            ViewRect::new(ViewPoint::default(), viewport_size),
            200.,
            all,
        )
    } else {
        source.for_each_node(&mut |n| {
            if view.is_node_effectively_visible(n.id) {
                all.push(n.id);
            }
        });
    }
}

#[derive(Debug, Clone, Copy)]
struct NodeFeatures {
    node: NodeId,
    x: [f32; 3],
    y: [f32; 3],
}

#[derive(Debug, Clone, Copy)]
struct AxisSnap {
    distance: f32,
    adjustment: f32,
    coordinate: f32,
    moving: NodeId,
    candidate: NodeId,
    moving_feature: usize,
    candidate_feature: usize,
}

impl AxisSnap {
    fn lock(self) -> AxisSnapLock {
        AxisSnapLock {
            moving: self.moving,
            candidate: self.candidate,
            moving_feature: self.moving_feature,
            candidate_feature: self.candidate_feature,
        }
    }

    fn is_better_than(self, other: Self) -> bool {
        self.distance
            .total_cmp(&other.distance)
            .then_with(|| self.candidate.cmp(&other.candidate))
            .then_with(|| self.moving.cmp(&other.moving))
            .then_with(|| self.candidate_feature.cmp(&other.candidate_feature))
            .then_with(|| self.moving_feature.cmp(&other.moving_feature))
            == Ordering::Less
    }
}

fn axis_features(origin: f32, extent: f32) -> [f32; 3] {
    [origin, origin + extent * 0.5, origin + extent]
}

fn node_features<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    node: NodeId,
    delta: CanvasPoint,
) -> Option<NodeFeatures> {
    let rect = view.node_rect(source, node)?;
    Some(NodeFeatures {
        node,
        x: axis_features(rect.origin.x + delta.x, rect.size.width),
        y: axis_features(rect.origin.y + delta.y, rect.size.height),
    })
}

fn retained_axis_snap<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    moving: NodeFeatures,
    lock: AxisSnapLock,
    is_x: bool,
    tolerance: f32,
) -> Option<AxisSnap> {
    if moving.node != lock.moving {
        return None;
    }
    if !view.is_node_effectively_visible(lock.candidate) {
        return None;
    }
    let c = node_features(source, view, lock.candidate, CanvasPoint::default())?;
    let mv = *if is_x { &moving.x } else { &moving.y }.get(lock.moving_feature)?;
    let cv = *if is_x { &c.x } else { &c.y }.get(lock.candidate_feature)?;
    let adjustment = cv - mv;
    (adjustment.abs() <= tolerance).then_some(AxisSnap {
        distance: adjustment.abs(),
        adjustment,
        coordinate: cv,
        moving: lock.moving,
        candidate: lock.candidate,
        moving_feature: lock.moving_feature,
        candidate_feature: lock.candidate_feature,
    })
}

fn best_axis_snap(
    mut best: Option<AxisSnap>,
    moving: NodeId,
    candidate: NodeId,
    moving_features: [f32; 3],
    candidate_features: [f32; 3],
    tolerance: f32,
) -> Option<AxisSnap> {
    for (mf, mv) in moving_features.into_iter().enumerate() {
        for (cf, cv) in candidate_features.into_iter().enumerate() {
            let adjustment = cv - mv;
            let distance = adjustment.abs();
            if distance <= tolerance {
                let incoming = AxisSnap {
                    distance,
                    adjustment,
                    coordinate: cv,
                    moving,
                    candidate,
                    moving_feature: mf,
                    candidate_feature: cf,
                };
                if best.is_none_or(|cur| incoming.is_better_than(cur)) {
                    best = Some(incoming);
                }
            }
        }
    }
    best
}

/// Intersect size and containment constraints before scaling either dimension.
pub(super) struct UniformResize {
    anchor: CanvasPoint,
    desired: f32,
    limits: [AxisLimits; 2],
    centered: bool,
    minimum: CanvasSize,
    initial: CanvasSize,
    minimum_lengths: [f32; 2],
}

impl UniformResize {
    pub fn new(
        initial: CanvasRect,
        handle: ResizeHandle,
        delta: CanvasPoint,
        settings: GestureSettings,
        centered: bool,
    ) -> Self {
        use ResizeHandle::*;
        let ax = match handle {
            Left | TopLeft | BottomLeft => 1.0,
            Top | Bottom => 0.5,
            _ => 0.0,
        };
        let ay = match handle {
            Top | TopLeft | TopRight => 1.0,
            Left | Right => 0.5,
            _ => 0.0,
        };
        let anchor = position_in_rect(initial, if centered { (0.5, 0.5) } else { (ax, ay) });
        // Project onto the signed handle vector so crossing the diagonal never switches axes.
        let factor = if centered { 0.5 } else { 1. };
        let x = (1. - 2. * ax) * initial.size.width * factor;
        let y = (1. - 2. * ay) * initial.size.height * factor;
        let length = x.hypot(y);
        let mut desired = 1. + (delta.x * (x / length) + delta.y * (y / length)) / length;
        if !centered && let Some(grid) = settings.grid_snap.filter(|g| g.is_positive_finite()) {
            let (offset, span, step) = if x.abs() >= y.abs() {
                (anchor.x, x, grid.width)
            } else {
                (anchor.y, y, grid.height)
            };
            desired = (((offset + span * desired) / step).round() * step - offset) / span;
        }
        Self {
            anchor,
            desired,
            centered,
            initial: initial.size,
            minimum_lengths: [0.; 2],
            limits: [AxisLimits::unbounded(); 2],
            minimum: if settings.min_node_size.is_positive_finite() {
                settings.min_node_size
            } else {
                min_resize_size(settings)
            },
        }
    }

    pub fn constrain(
        &mut self,
        rect: CanvasRect,
        sizing: crate::NodeSizing,
        extent: Option<ResizeExtent>,
    ) {
        for (i, (len, axis, minimum)) in [
            (rect.size.width, sizing.width, self.minimum.width),
            (rect.size.height, sizing.height, self.minimum.height),
        ]
        .into_iter()
        .enumerate()
        {
            let limits = &mut self.limits[i];
            let mut low = effective_min_len(len, minimum);
            if let crate::AxisSize::Range { min, max } = axis {
                low = low.max(min.unwrap_or_default());
                if let Some(hi) = max {
                    limits.max = limits.max.min(hi / len);
                }
            }
            limits.min = limits.min.max(low / len);
            // Keep the bound in pixels too, avoiding a lossy round trip through scale.
            let span = [self.initial.width, self.initial.height][i];
            self.minimum_lengths[i] = self.minimum_lengths[i].max(low * (span / len));
        }
        if let Some(extent) = extent {
            let bounds = extent.bounds;
            // A fixed-size parent in the group translates with its center. In its
            // moving coordinate system each child side scales about that center.
            let a = if extent.moving {
                bounds.center().unwrap_or(self.anchor)
            } else {
                self.anchor
            };
            // Each side imposes (side - anchor) * scale <= bound - anchor.
            for (i, (distance, available)) in [
                (a.x - rect.left(), a.x - bounds.left()),
                (rect.right() - a.x, bounds.right() - a.x),
                (a.y - rect.top(), a.y - bounds.top()),
                (rect.bottom() - a.y, bounds.bottom() - a.y),
            ]
            .into_iter()
            .enumerate()
            {
                let limits = &mut self.limits[i / 2];
                if distance > 0.0 {
                    limits.max = limits.max.min(available / distance);
                } else if distance < 0.0 {
                    limits.min = limits.min.max(available / distance);
                } else if available < 0.0 {
                    limits.max = 0.0;
                }
            }
        }
    }

    /// A fixed card translates by its center displacement. A collapsed follower
    /// translates by its owner's displacement, even when their centers differ.
    pub fn constrain_translation(
        &mut self,
        rect: CanvasRect,
        center: CanvasPoint,
        extent: CanvasRect,
        parent: Option<&super::group_resize::ResizeMember>,
    ) {
        let parent_center = parent
            .filter(|p| p.movable)
            .and_then(|p| p.rect.center())
            .unwrap_or(self.anchor);
        let (left, right, top, bottom) = if parent.is_some_and(|p| p.resizable) {
            (extent.left(), extent.right(), extent.top(), extent.bottom())
        } else {
            (
                parent_center.x,
                parent_center.x,
                parent_center.y,
                parent_center.y,
            )
        };
        for (i, (distance, gap)) in [
            (left - center.x, rect.left() - extent.left()),
            (center.x - right, extent.right() - rect.right()),
            (top - center.y, rect.top() - extent.top()),
            (center.y - bottom, extent.bottom() - rect.bottom()),
        ]
        .into_iter()
        .enumerate()
        {
            let limits = &mut self.limits[i / 2];
            // Relative displacement must satisfy (scale - 1) * distance <= gap.
            if distance > 0.0 {
                limits.max = limits.max.min(1.0 + gap / distance);
            } else if distance < 0.0 {
                limits.min = limits.min.max(1.0 + gap / distance);
            } else if gap < 0.0 {
                limits.max = 0.0;
            }
        }
    }

    pub fn scale(self) -> (CanvasPoint, f32) {
        let [x, y] = self.limits;
        let limits = AxisLimits {
            min: x.min.max(y.min),
            max: x.max.min(y.max),
        };
        (self.anchor, limits.clamp(self.desired).unwrap_or(1.0))
    }
}

pub(super) struct ResizeExtent {
    bounds: CanvasRect,
    moving: bool,
}

pub(super) fn resize_extent<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    node: &crate::NodeFacts<'_>,
    members: Option<&BTreeMap<NodeId, super::group_resize::ResizeMember>>,
) -> Option<ResizeExtent> {
    match node.extent {
        NodeExtent::Unbounded => None,
        NodeExtent::Rect(bounds) => Some(ResizeExtent {
            bounds,
            moving: false,
        }),
        NodeExtent::Container => {
            let parent = node.container?;
            if members.is_none()
                && node.expand_container
                && container_is_growable(source, view, &source.policy(), parent)
            {
                return None;
            }
            let member = members.and_then(|members| members.get(&parent));
            // A uniformly scaled parent and child preserve their relative bounds.
            if member.is_some_and(|m| m.resizable) {
                return None;
            }
            Some(ResizeExtent {
                bounds: view.node_rect(source, parent)?,
                moving: member.is_some_and(|m| m.movable),
            })
        }
    }
}

pub(super) fn scaled_rect(rect: CanvasRect, anchor: CanvasPoint, scale: f32) -> CanvasRect {
    if scale == 1.0 {
        return rect;
    }
    let d = rect.origin - anchor;
    CanvasRect::new(
        anchor + CanvasPoint::new(d.x * scale, d.y * scale),
        CanvasSize::new(rect.size.width * scale, rect.size.height * scale),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_diagonal_projection_is_continuous_across_opposite_signs() {
        let initial = CanvasRect::new(CanvasPoint::default(), CanvasSize::new(100., 100.));
        let settings = GestureSettings::default();
        let width = |dy| {
            UniformResize::new(
                initial,
                ResizeHandle::BottomRight,
                CanvasPoint::new(30., dy),
                settings,
                false,
            )
            .scale()
            .1 * 100.
        };
        assert!((width(-30.) - 100.).abs() < 0.001);
        assert!((width(-29.9) - width(-30.1)).abs() < 0.11);
    }
    #[test]
    fn quadratic_pan_caps_diagonals_and_uses_safe_edges() {
        let settings = GestureSettings {
            auto_pan_band_px: 40.,
            auto_pan_speed_px_per_sec: 400.,
            ..Default::default()
        };
        let velocity = |x, y| {
            auto_pan_velocity(
                ViewPoint::new(x, y),
                ViewSize::new(800., 600.),
                settings,
                crate::ViewInsets::all(20.),
            )
        };
        assert_eq!(velocity(40., 100.), ViewDelta::new(100., 0.));
        let diagonal = velocity(20., 20.);
        assert!((diagonal.x.hypot(diagonal.y) - 400.).abs() < 0.001);
    }
    #[test]
    fn equal_spacing_acquires_within_the_full_pointer_displacement_tolerance() {
        for horizontal in [true, false] {
            let rect = |start, length| {
                if horizontal {
                    CanvasRect::new(CanvasPoint::new(start, 0.0), CanvasSize::new(length, 20.0))
                } else {
                    CanvasRect::new(CanvasPoint::new(0.0, start), CanvasSize::new(20.0, length))
                }
            };
            let mut neighbors = [
                (NodeId::from_u64(1), rect(0.0, 40.0)),
                (NodeId::from_u64(2), rect(160.0, 40.0)),
            ];
            let (delta, guide) =
                spacing_snap(rect(77.0, 30.0), &mut neighbors, horizontal, 8.0).unwrap();
            assert_eq!(delta, 8.0);
            assert_eq!(guide.gap, 45.0);
            assert!(spacing_snap(rect(76.0, 30.0), &mut neighbors, horizontal, 8.0).is_none());
            for (start, retained) in [(73., true), (72., false)] {
                assert_eq!(
                    spacing_snap_into(
                        rect(start, 30.),
                        &mut neighbors,
                        horizontal,
                        8.,
                        &mut Vec::new(),
                        Some(guide)
                    )
                    .is_some(),
                    retained
                );
            }
        }
    }

    #[test]
    fn spacing_uses_outer_edges_of_overlapping_neighbors() {
        let rect = |start, width| {
            CanvasRect::new(CanvasPoint::new(start, 0.0), CanvasSize::new(width, 20.0))
        };
        let mut neighbors = [
            (NodeId::from_u64(1), rect(0.0, 100.0)),
            (NodeId::from_u64(2), rect(35.0, 30.0)),
            (NodeId::from_u64(3), rect(180.0, 40.0)),
        ];
        let (delta, guide) = spacing_snap(rect(129.0, 30.0), &mut neighbors, true, 6.0).unwrap();
        assert_eq!(delta, -4.0);
        assert_eq!(guide.gap, 25.0);
        assert_eq!(guide.span_a.0.x, 100.0);

        neighbors[2].1 = rect(120.0, 30.0);
        assert!(spacing_snap(rect(205.0, 30.0), &mut neighbors, true, 6.0).is_none());
        let (delta, guide) = spacing_snap(rect(174.0, 30.0), &mut neighbors, true, 6.0).unwrap();
        assert_eq!(delta, -4.0);
        assert_eq!(guide.gap, 20.0);
        assert_eq!(
            guide.span_a,
            (CanvasPoint::new(100.0, 10.0), CanvasPoint::new(120.0, 10.0))
        );
    }
}
