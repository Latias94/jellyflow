//! Viewport-aware placement shared by native edge label renderers.

use crate::{HierarchicalSpatialIndex, ViewPoint, ViewRect, ViewSize, ViewportTransform};

const LABEL_EDGE_MARGIN_PX: f32 = 4.0;
const LABEL_GAP_PX: f32 = 4.0;
const MAX_SEARCH_STEPS: usize = 12;

/// A measured edge label ready for placement in view coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeLabelCandidate {
    pub center: ViewPoint,
    pub size: ViewSize,
    pub bend_handle: Option<(ViewPoint, f32)>,
    pub pinned: bool,
}

impl EdgeLabelCandidate {
    pub const fn new(center: ViewPoint, size: ViewSize) -> Self {
        Self {
            center,
            size,
            bend_handle: None,
            pinned: false,
        }
    }

    #[must_use]
    pub const fn with_bend_handle(mut self, bend_handle: Option<(ViewPoint, f32)>) -> Self {
        self.bend_handle = bend_handle;
        self
    }

    #[must_use]
    pub const fn with_pinned(mut self, pinned: bool) -> Self {
        self.pinned = pinned;
        self
    }
}

/// Resolves the clamped label rectangle, clearing its bend handle and previously placed labels
/// when the viewport admits a collision-free position.
#[must_use]
pub fn resolve_edge_label_rect(
    center: ViewPoint,
    size: ViewSize,
    viewport: ViewRect,
    bend_handle: Option<(ViewPoint, f32)>,
    placed_same_edge: &[ViewRect],
) -> Option<ViewRect> {
    solve_label(
        viewport,
        EdgeLabelCandidate::new(center, size).with_bend_handle(bend_handle),
        |rect| {
            let mut span = None;
            for &obstacle in placed_same_edge {
                include_blocker(&mut span, rect, obstacle, LABEL_GAP_PX);
            }
            span
        },
    )
}

/// Places pinned labels first, then settles auto labels against nearby labels and card bounds.
/// The return slots follow the input order. In crowded regions the search uses a bounded number
/// of local queries and falls back to the clamped anchor when no position is found.
#[must_use]
pub fn resolve_edge_label_rects(
    viewport: ViewRect,
    candidates: &[EdgeLabelCandidate],
    obstacles: &[ViewRect],
) -> Vec<Option<ViewRect>> {
    let mut occupied = Vec::new();
    let mut index = HierarchicalSpatialIndex::default();
    let identity = ViewportTransform::default();
    let insert = |index: &mut HierarchicalSpatialIndex<usize>,
                  occupied: &mut Vec<ViewRect>,
                  rect: ViewRect| {
        if let Some(bounds) = rect.to_canvas_rect(identity) {
            index.upsert(occupied.len(), bounds);
            occupied.push(rect);
        }
    };
    for &rect in obstacles {
        insert(&mut index, &mut occupied, rect);
    }
    let mut results = vec![None; candidates.len()];
    for pinned in [true, false] {
        for (slot, &candidate) in candidates
            .iter()
            .enumerate()
            .filter(|(_, c)| c.pinned == pinned)
        {
            let rect = solve_label(viewport, candidate, |rect| {
                let bounds = rect.to_canvas_rect(identity)?.expand(LABEL_GAP_PX)?;
                let mut span = None;
                let mut checked = 0;
                let _ = index.any_in_rect(bounds, |key| {
                    include_blocker(&mut span, rect, occupied[key], LABEL_GAP_PX);
                    checked += 1;
                    checked >= 1024
                });
                span
            });
            if let Some(rect) = rect {
                insert(&mut index, &mut occupied, rect);
            }
            results[slot] = rect;
        }
    }
    results
}

fn solve_label(
    viewport: ViewRect,
    candidate: EdgeLabelCandidate,
    blockers: impl Fn(ViewRect) -> Option<(f32, f32)>,
) -> Option<ViewRect> {
    let EdgeLabelCandidate {
        center,
        size,
        bend_handle,
        pinned,
    } = candidate;
    if !center.is_finite() || !size.is_positive_finite() {
        return None;
    }
    let mut initial = ViewRect::new(
        ViewPoint::new(center.x - size.width * 0.5, center.y - size.height * 0.5),
        size,
    );
    let (min_y, max_y) = if viewport.is_positive_finite() {
        initial = viewport.clamp_child(initial, LABEL_EDGE_MARGIN_PX);
        let min = viewport.top() + LABEL_EDGE_MARGIN_PX;
        let max = (viewport.bottom() - LABEL_EDGE_MARGIN_PX - size.height).max(min);
        (min, max)
    } else {
        (f32::NEG_INFINITY, f32::INFINITY)
    };
    if !initial.is_positive_finite() {
        return None;
    }
    if pinned {
        return Some(initial);
    }
    let blocked = |rect: ViewRect| {
        let mut span = blockers(rect);
        if let Some((point, clearance)) = bend_handle.filter(|(point, _)| point.is_finite()) {
            let gap = if clearance.is_finite() {
                clearance.max(0.0)
            } else {
                0.0
            };
            if point.x >= rect.left() - gap
                && point.x <= rect.right() + gap
                && point.y > rect.top() - gap
                && point.y < rect.bottom() + gap
            {
                extend_span(&mut span, point.y - gap, point.y + gap);
            }
        }
        span
    };
    let Some((top, bottom)) = blocked(initial) else {
        return Some(initial);
    };
    let mut best: Option<(f32, ViewRect)> = None;
    for up in [true, false] {
        let mut y = if up { top - size.height } else { bottom };
        for _ in 0..MAX_SEARCH_STEPS {
            if y < min_y || y > max_y || !y.is_finite() {
                break;
            }
            let rect = ViewRect::new(ViewPoint::new(initial.left(), y), size);
            if !rect.is_positive_finite() {
                break;
            }
            let Some((top, bottom)) = blocked(rect) else {
                let displacement = (rect.top() - initial.top()).abs();
                let better = best
                    .as_ref()
                    .is_none_or(|(best_dist, _)| displacement + 1e-3 < *best_dist);
                if better {
                    best = Some((displacement, rect));
                }
                break;
            };
            let next = if up { top - size.height } else { bottom };
            if next == y {
                break;
            }
            y = next;
        }
    }
    Some(best.map_or(initial, |(_, rect)| rect))
}

fn include_blocker(span: &mut Option<(f32, f32)>, rect: ViewRect, obstacle: ViewRect, gap: f32) {
    let top = obstacle.top() - gap;
    let bottom = obstacle.bottom() + gap;
    if obstacle.is_positive_finite()
        && rect.left() < obstacle.right()
        && rect.right() > obstacle.left()
        && rect.top() < bottom
        && rect.bottom() > top
    {
        extend_span(span, top, bottom);
    }
}

fn extend_span(span: &mut Option<(f32, f32)>, top: f32, bottom: f32) {
    *span = Some(span.map_or((top, bottom), |(a, b)| (a.min(top), b.max(bottom))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flips_below_bend_handle_near_top_and_stacks_sibling_labels() {
        let vp = ViewRect::new(ViewPoint::default(), ViewSize::new(600.0, 400.0));
        let size = ViewSize::new(80.0, 20.0);

        // Centered handle: lifts above.
        let lifted = resolve_edge_label_rect(
            ViewPoint::new(200.0, 150.0),
            size,
            vp,
            Some((ViewPoint::new(200.0, 150.0), 12.0)),
            &[],
        )
        .unwrap();
        assert!(lifted.origin.y + lifted.size.height <= 150.0 - 12.0 + 1e-3);

        // Near top edge: flips below instead of collapsing back onto the handle.
        let flipped = resolve_edge_label_rect(
            ViewPoint::new(200.0, 14.0),
            size,
            vp,
            Some((ViewPoint::new(200.0, 14.0), 12.0)),
            &[],
        )
        .unwrap();
        assert!(flipped.origin.y >= 14.0 + 12.0 - 1e-3);

        // Two colliding labels on the same edge stack without overlap or handle collision.
        let second = resolve_edge_label_rect(
            ViewPoint::new(200.0, 154.0),
            size,
            vp,
            Some((ViewPoint::new(200.0, 150.0), 12.0)),
            &[lifted],
        )
        .unwrap();
        assert!(
            second.origin.y + second.size.height <= lifted.origin.y - LABEL_GAP_PX + 1e-3
                || second.origin.y >= 150.0 + 12.0 - 1e-3
        );
    }

    #[test]
    fn prefers_smaller_vertical_displacement_over_jumping_past_tall_card() {
        let vp = ViewRect::new(ViewPoint::default(), ViewSize::new(800.0, 500.0));
        let size = ViewSize::new(120.0, 22.0);
        // A tall card sits right above the label's initial collision, whereas downward space is open.
        let card_above = ViewRect::new(ViewPoint::new(320.0, 120.0), ViewSize::new(150.0, 72.0));
        let sibling_label = ViewRect::new(ViewPoint::new(330.0, 194.0), size);
        let resolved = resolve_edge_label_rects(
            vp,
            &[
                EdgeLabelCandidate::new(ViewPoint::new(390.0, 205.0), size).with_pinned(true),
                EdgeLabelCandidate::new(ViewPoint::new(390.0, 204.0), size),
            ],
            &[card_above],
        );
        let settled = resolved[1].expect("auto label should settle");
        assert!(!settled.intersects(card_above));
        assert!(!settled.intersects(sibling_label));
        // Settles tightly below the sibling (~220px) instead of vaulting above the tall card (< 120px).
        assert!(settled.top() >= sibling_label.bottom() + LABEL_GAP_PX - 1e-3);
        assert!(settled.top() < 240.0);
    }
}
