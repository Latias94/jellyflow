//! Viewport-aware placement shared by native edge label renderers.

use crate::spatial::LabelLayoutScratch;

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
    LabelLayoutScratch::default().resolve(viewport, candidates, obstacles)
}

impl LabelLayoutScratch {
    /// Resolve slots in input order, retaining storage across passes. Keep every
    /// obstacle reachable by the vertical search, including off-anchor cards.
    pub fn resolve(
        &mut self,
        viewport: ViewRect,
        candidates: &[EdgeLabelCandidate],
        obstacles: &[ViewRect],
    ) -> Vec<Option<ViewRect>> {
        let mut out = Vec::new();
        self.resolve_into(viewport, candidates, obstacles, &mut out);
        out
    }
    pub fn resolve_into(
        &mut self,
        viewport: ViewRect,
        candidates: &[EdgeLabelCandidate],
        obstacles: &[ViewRect],
        results: &mut Vec<Option<ViewRect>>,
    ) {
        results.clear();
        if candidates.is_empty() {
            return;
        }
        thread_local! {static SEEN:std::cell::RefCell<rustc_hash::FxHashSet<[u32;4]>>=Default::default();}
        SEEN.with_borrow_mut(|seen| {
            seen.clear();
            let Self {
                index,
                occupied,
                query,
            } = self;
            let previous = occupied.len();
            occupied.clear();
            let identity = ViewportTransform::default();
            let mut insert = |index: &mut HierarchicalSpatialIndex<usize>,
                              occupied: &mut Vec<ViewRect>,
                              rect: ViewRect| {
                if let Some(bounds) = rect.to_canvas_rect(identity)
                    && seen.insert(
                        [rect.left(), rect.top(), rect.right(), rect.bottom()].map(f32::to_bits),
                    )
                {
                    index.upsert(occupied.len(), bounds);
                    occupied.push(rect);
                }
            };
            for &rect in obstacles {
                insert(index, occupied, rect);
            }
            // Keep unchanged obstacle buckets. Drop any tail (including previously
            // placed labels) before the first query of this pass.
            for stale in occupied.len()..previous {
                index.remove(stale);
            }
            results.resize(candidates.len(), None);

            for pinned in [true, false] {
                for (slot, &candidate) in candidates
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.pinned == pinned)
                {
                    let rect = solve_label(viewport, candidate, |rect| {
                        let bounds = rect.to_canvas_rect(identity)?.expand(LABEL_GAP_PX)?;
                        let mut span = None;
                        for &key in index.query_rect_into_with_scratch(bounds, query) {
                            include_blocker(&mut span, rect, occupied[key], LABEL_GAP_PX);
                        }
                        span
                    });
                    if let Some(rect) = rect {
                        insert(index, occupied, rect);
                    }
                    results[slot] = rect;
                }
            }
        });
    }
}

fn solve_label(
    viewport: ViewRect,
    candidate: EdgeLabelCandidate,
    mut blockers: impl FnMut(ViewRect) -> Option<(f32, f32)>,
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
    let size = if viewport.is_positive_finite() {
        ViewSize::new(
            size.width.min(viewport.size.width),
            size.height.min(viewport.size.height),
        )
    } else {
        size
    };
    let mut initial = ViewRect::new(
        ViewPoint::new(center.x - size.width * 0.5, center.y - size.height * 0.5),
        size,
    );
    let (min_y, max_y) = if viewport.is_positive_finite() {
        let margin = LABEL_EDGE_MARGIN_PX
            .min((viewport.size.width - size.width) * 0.5)
            .min((viewport.size.height - size.height) * 0.5);
        initial = viewport.clamp_child(initial, margin);
        let min = viewport.top() + margin;
        let max = (viewport.bottom() - margin - size.height).max(min);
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
    let mut blocked = |rect: ViewRect| {
        let mut span = blockers(rect);
        if let Some((point, clearance)) = bend_handle.filter(|(point, _)| point.is_finite()) {
            let gap = if clearance.is_finite() {
                clearance.max(0.0)
            } else {
                0.0
            };
            let top = point.y - gap;
            let bottom = point.y + gap;
            if point.x >= rect.left() - gap
                && point.x <= rect.right() + gap
                && rect.top() < bottom
                && rect.bottom() > top
            {
                extend_span(&mut span, top, bottom);
            }
        }
        span
    };
    let Some((top, bottom)) = blocked(initial) else {
        return Some(initial);
    };
    let mut best: Option<(f32, ViewRect)> = None;
    for up in [true, false] {
        let (mut top, mut bottom) = (top, bottom);
        for _ in 0..MAX_SEARCH_STEPS {
            let mut y = if up { top - size.height } else { bottom };
            if up {
                while y.is_finite() && y + size.height > top {
                    y = y.next_down();
                }
            } else {
                while y.is_finite() && y < bottom {
                    y = y.next_up();
                }
            }
            if y < min_y || y > max_y || !y.is_finite() {
                break;
            }
            let rect = ViewRect::new(ViewPoint::new(initial.left(), y), size);
            if !rect.is_positive_finite() {
                break;
            }
            let Some(next_span) = blocked(rect) else {
                let displacement = (rect.top() - initial.top()).abs();
                let better = best
                    .as_ref()
                    .is_none_or(|(best_dist, _)| displacement + 1e-3 < *best_dist);
                if better {
                    best = Some((displacement, rect));
                }
                break;
            };
            (top, bottom) = next_span;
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
    fn label_lifts_past_a_blocker_when_subtraction_rounds_up() {
        let viewport = ViewRect::new(ViewPoint::default(), ViewSize::new(100.0, 75.0));
        let size = ViewSize::new(20.0, 9.4);
        let obstacle = ViewRect::new(ViewPoint::new(40.0, 60.2), ViewSize::new(20.0, 10.0));
        let top = obstacle.top() - LABEL_GAP_PX;
        let rounded_y = top - size.height;
        assert!(rounded_y + size.height > top);
        let rect = resolve_edge_label_rect(
            ViewPoint::new(50.0, 60.0),
            size,
            viewport,
            None,
            &[obstacle],
        )
        .unwrap();
        assert_eq!(rect.top(), rounded_y.next_down());
        assert!(rect.bottom() <= top);
    }

    #[test]
    fn bend_handle_clearance_uses_the_same_rounded_boundaries_in_both_directions() {
        for (point_y, clearance, label_height, viewport_height, up) in [
            (26.0, 1.1, 8.7, 38.0, true),
            (24.4, 4.2, 8.0, 38.0, true),
            (10.1, 6.2, 18.0, 80.0, false),
        ] {
            let viewport =
                ViewRect::new(ViewPoint::default(), ViewSize::new(100.0, viewport_height));
            let handle = ViewPoint::new(50.0, point_y);
            let rect = resolve_edge_label_rect(
                handle,
                ViewSize::new(20.0, label_height),
                viewport,
                Some((handle, clearance)),
                &[],
            )
            .unwrap();
            if up {
                assert!(rect.bottom() <= point_y - clearance, "{rect:?}");
            } else {
                assert_eq!(rect.top(), point_y + clearance);
            }
        }
    }

    #[test]
    fn a_dense_spatial_cell_keeps_the_intersecting_blocker() {
        let viewport = ViewRect::new(ViewPoint::default(), ViewSize::new(500.0, 500.0));
        let blockers = (0..1024).map(|index| {
            ViewRect::new(
                ViewPoint::new(
                    30.0 + (index % 32) as f32 * 2.0,
                    100.0 + (index / 32) as f32 * 2.0,
                ),
                ViewSize::new(1.0, 1.0),
            )
        });
        let card = ViewRect::new(ViewPoint::new(195.0, 95.0), ViewSize::new(20.0, 10.0));
        let obstacles: Vec<_> = blockers.chain([card]).collect();
        let candidate =
            EdgeLabelCandidate::new(ViewPoint::new(200.0, 100.0), ViewSize::new(20.0, 12.0));
        let rect = resolve_edge_label_rects(viewport, &[candidate], &obstacles)[0].unwrap();
        assert!(
            rect.bottom() <= card.top() - LABEL_GAP_PX
                || rect.top() >= card.bottom() + LABEL_GAP_PX
        );
    }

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

#[test]
fn identical_obstacles_and_fallback_labels_share_one_bucket_entry() {
    let size = ViewSize::new(40., 18.);
    let candidate = EdgeLabelCandidate::new(ViewPoint::new(24., 13.), size);
    let viewport = ViewRect::new(ViewPoint::default(), ViewSize::new(48., 26.));
    let obstacle = ViewRect::new(ViewPoint::new(4., 4.), size);
    let mut scratch = LabelLayoutScratch::default();
    let mut candidates = vec![candidate; 512];
    candidates[511] = candidate.with_pinned(true);
    let output = scratch.resolve(viewport, &candidates, &[obstacle; 512]);
    assert!(output.iter().all(|r| *r == Some(obstacle)));
    assert_eq!(scratch.occupied.len(), 1);
}
