//! Viewport-aware edge label placement that clears bend handles and sibling labels.

use crate::{ViewPoint, ViewRect, ViewSize};

const LABEL_EDGE_MARGIN_PX: f32 = 4.0;
const SIBLING_LABEL_GAP_PX: f32 = 4.0;

/// Resolves an edge label's final view-local rectangle so it:
/// 1. Clears any active bend handle on the same edge by `clearance_px` (preferring
///    above the handle, flipping below when lifting above would violate the top margin).
/// 2. Stacks cleanly clear of already-placed sibling labels on the same edge.
/// 3. Clamps cleanly inside `viewport` when `viewport` is positive and finite.
#[must_use]
pub fn resolve_edge_label_rect(
    center: ViewPoint,
    size: ViewSize,
    viewport: ViewRect,
    bend_handle: Option<(ViewPoint, f32)>,
    placed_same_edge: &[ViewRect],
) -> Option<ViewRect> {
    if !center.is_finite() || !size.is_positive_finite() {
        return None;
    }
    let has_viewport = viewport.is_positive_finite();
    let min_x = if has_viewport {
        viewport.origin.x + LABEL_EDGE_MARGIN_PX
    } else {
        f32::NEG_INFINITY
    };
    let max_x = if has_viewport {
        (viewport.origin.x + viewport.size.width - LABEL_EDGE_MARGIN_PX - size.width).max(min_x)
    } else {
        f32::INFINITY
    };
    let min_y = if has_viewport {
        viewport.origin.y + LABEL_EDGE_MARGIN_PX
    } else {
        f32::NEG_INFINITY
    };
    let max_y = if has_viewport {
        (viewport.origin.y + viewport.size.height - LABEL_EDGE_MARGIN_PX - size.height).max(min_y)
    } else {
        f32::INFINITY
    };

    let mut left = center.x - size.width * 0.5;
    if has_viewport {
        left = left.clamp(min_x, max_x);
    }
    let mut top = center.y - size.height * 0.5;
    let make = |t: f32| ViewRect::new(ViewPoint::new(left, t), size);

    let hits_handle = |rect: ViewRect| {
        bend_handle.is_some_and(|(hpos, clearance)| {
            let c = if clearance.is_finite() {
                clearance.max(0.0)
            } else {
                0.0
            };
            hpos.is_finite()
                && hpos.x >= rect.origin.x - c
                && hpos.x <= rect.origin.x + rect.size.width + c
                && hpos.y >= rect.origin.y - c
                && hpos.y <= rect.origin.y + rect.size.height + c
        })
    };
    let overlaps_sibling = |rect: ViewRect, other: ViewRect| {
        rect.origin.x < other.origin.x + other.size.width
            && other.origin.x < rect.origin.x + rect.size.width
            && rect.origin.y < other.origin.y + other.size.height + SIBLING_LABEL_GAP_PX
            && other.origin.y < rect.origin.y + rect.size.height + SIBLING_LABEL_GAP_PX
    };
    let hits_sibling = |rect: ViewRect| {
        placed_same_edge
            .iter()
            .any(|&other| overlaps_sibling(rect, other))
    };

    // 1. Clear BendHandle: prefer lifting above; flip below if top margin would push it back.
    if let Some((hpos, clearance)) = bend_handle
        && hpos.is_finite()
        && hits_handle(make(top))
    {
        let c = if clearance.is_finite() {
            clearance.max(0.0)
        } else {
            0.0
        };
        let above = hpos.y - c - size.height;
        let below = hpos.y + c;
        if !has_viewport || above >= min_y {
            top = above;
        } else if below <= max_y {
            top = below;
        } else {
            top = if (hpos.y - min_y) >= (max_y + size.height - hpos.y) {
                min_y
            } else {
                max_y
            };
        }
    }

    // 2. Stack clear of already-placed sibling labels on the same edge while preserving handle clearance.
    if hits_sibling(make(top)) {
        let mut up = top;
        let mut down = top;
        let mut chosen = None;
        for _ in 0..8 {
            if let Some(blocker) = placed_same_edge
                .iter()
                .copied()
                .find(|&other| overlaps_sibling(make(up), other))
            {
                up = blocker.origin.y - SIBLING_LABEL_GAP_PX - size.height;
            }
            let r_up = make(up);
            if (!has_viewport || up >= min_y) && !hits_handle(r_up) && !hits_sibling(r_up) {
                chosen = Some(up);
                break;
            }
            if let Some(blocker) = placed_same_edge
                .iter()
                .copied()
                .find(|&other| overlaps_sibling(make(down), other))
            {
                down = blocker.origin.y + blocker.size.height + SIBLING_LABEL_GAP_PX;
            }
            let r_down = make(down);
            if (!has_viewport || down <= max_y) && !hits_handle(r_down) && !hits_sibling(r_down) {
                chosen = Some(down);
                break;
            }
            if let Some((hpos, clearance)) = bend_handle
                && hpos.is_finite()
                && hits_handle(r_down)
            {
                let c = if clearance.is_finite() {
                    clearance.max(0.0)
                } else {
                    0.0
                };
                down = hpos.y + c;
            }
            if let Some((hpos, clearance)) = bend_handle
                && hpos.is_finite()
                && hits_handle(r_up)
            {
                let c = if clearance.is_finite() {
                    clearance.max(0.0)
                } else {
                    0.0
                };
                up = hpos.y - c - size.height;
            }
        }
        if let Some(y) = chosen {
            top = y;
        }
    }

    if has_viewport {
        top = top.clamp(min_y, max_y);
    }
    let rect = ViewRect::new(ViewPoint::new(left, top), size);
    rect.is_positive_finite().then_some(rect)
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
            second.origin.y + second.size.height <= lifted.origin.y - SIBLING_LABEL_GAP_PX + 1e-3
                || second.origin.y >= 150.0 + 12.0 - 1e-3
        );
    }
}
