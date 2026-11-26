use std::cmp::Ordering;
use std::collections::BTreeMap;

use jellyflow::{CanvasPoint, CanvasRect, CanvasSize, HierarchicalSpatialIndex, NodeId};

use crate::projection::{
    CoordinateFrame, Placements, PreparedInput, checked_f32, checked_point, placements_from_centers,
};
use crate::{LayoutDirection, LayoutError};

#[derive(Debug, Clone, Copy)]
struct NodeInfo {
    size: CanvasSize,
    current_center: CanvasPoint,
    pinned: bool,
}

pub(crate) fn run(input: &PreparedInput) -> Result<Placements, LayoutError> {
    if input.nodes.is_empty() {
        return Ok(Placements {
            nodes: BTreeMap::new(),
            edge_routes: Vec::new(),
            frame: CoordinateFrame::PreserveCanvasCoordinates,
        });
    }

    let infos: BTreeMap<NodeId, NodeInfo> = input
        .nodes
        .iter()
        .map(|n| {
            (
                n.id,
                NodeInfo {
                    size: n.size,
                    current_center: n.current_center,
                    pinned: n.pinned,
                },
            )
        })
        .collect();

    let gap = input.spacing.nodesep.max(0.0);
    let mut order: Vec<NodeId> = infos.keys().copied().collect();
    order.sort_by(|a, b| compare_nodes(&infos, *a, *b, input.direction));

    let mut placements: BTreeMap<NodeId, CanvasPoint> = BTreeMap::new();
    let mut placed_rects: BTreeMap<NodeId, CanvasRect> = BTreeMap::new();
    let mut spatial: HierarchicalSpatialIndex<NodeId> = HierarchicalSpatialIndex::default();

    for node in order {
        let info = infos[&node];
        let center = if info.pinned {
            info.current_center
        } else {
            resolve_center(node, info, &placed_rects, &spatial, gap, input.direction)?
        };
        let rect =
            rect_from_center(center, info.size).ok_or(LayoutError::InvalidNodeGeometry(node))?;
        let expanded = rect
            .expand(gap)
            .ok_or(LayoutError::InvalidNodeGeometry(node))?;
        placements.insert(node, center);
        placed_rects.insert(node, rect);
        spatial.upsert(node, expanded);
    }

    placements_from_centers(
        placements,
        &input.edges,
        CoordinateFrame::PreserveCanvasCoordinates,
    )
}

fn compare_nodes(
    infos: &BTreeMap<NodeId, NodeInfo>,
    left: NodeId,
    right: NodeId,
    direction: LayoutDirection,
) -> Ordering {
    let (l, r) = (infos[&left], infos[&right]);
    r.pinned
        .cmp(&l.pinned)
        .then_with(|| match direction {
            LayoutDirection::TopToBottom => l
                .current_center
                .y
                .total_cmp(&r.current_center.y)
                .then_with(|| l.current_center.x.total_cmp(&r.current_center.x)),
            LayoutDirection::BottomToTop => r
                .current_center
                .y
                .total_cmp(&l.current_center.y)
                .then_with(|| l.current_center.x.total_cmp(&r.current_center.x)),
            LayoutDirection::LeftToRight => l
                .current_center
                .x
                .total_cmp(&r.current_center.x)
                .then_with(|| l.current_center.y.total_cmp(&r.current_center.y)),
            LayoutDirection::RightToLeft => r
                .current_center
                .x
                .total_cmp(&l.current_center.x)
                .then_with(|| l.current_center.y.total_cmp(&r.current_center.y)),
        })
        .then_with(|| left.cmp(&right))
}

fn resolve_center(
    node: NodeId,
    info: NodeInfo,
    placed_rects: &BTreeMap<NodeId, CanvasRect>,
    spatial: &HierarchicalSpatialIndex<NodeId>,
    gap: f32,
    direction: LayoutDirection,
) -> Result<CanvasPoint, LayoutError> {
    let mut center = info.current_center;
    let max_shifts = placed_rects.len() * 2 + 2;
    for attempt in 0..=max_shifts {
        let rect =
            rect_from_center(center, info.size).ok_or(LayoutError::InvalidNodeGeometry(node))?;
        let candidates = spatial.query_rect(rect);

        // Jump past the FARTHEST colliding rect along `direction` so stacked nodes resolve in
        // near-linear time instead of stepping one colliding neighbor per pass.
        let mut farthest_shift: Option<CanvasPoint> = None;
        for placed_id in candidates {
            let Some(&other) = placed_rects.get(&placed_id) else {
                continue;
            };
            if overlaps_with_gap(rect, other, gap).ok_or(LayoutError::InvalidNodeGeometry(node))? {
                let candidate_next = shift_out(center, info.size, other, direction, gap)
                    .ok_or(LayoutError::InvalidNodeGeometry(node))?;
                let is_farther = farthest_shift.is_none_or(|cur| match direction {
                    LayoutDirection::TopToBottom => candidate_next.y > cur.y,
                    LayoutDirection::BottomToTop => candidate_next.y < cur.y,
                    LayoutDirection::LeftToRight => candidate_next.x > cur.x,
                    LayoutDirection::RightToLeft => candidate_next.x < cur.x,
                });
                if is_farther {
                    farthest_shift = Some(candidate_next);
                }
            }
        }
        let Some(next_center) = farthest_shift else {
            return Ok(center);
        };
        if attempt == max_shifts {
            return Err(LayoutError::UnresolvedOverlap(node));
        }
        center = next_center;
    }
    Err(LayoutError::UnresolvedOverlap(node))
}

fn rect_from_center(center: CanvasPoint, size: CanvasSize) -> Option<CanvasRect> {
    let rect = CanvasRect::new(
        checked_point(
            f64::from(center.x) - f64::from(size.width) * 0.5,
            f64::from(center.y) - f64::from(size.height) * 0.5,
        )?,
        size,
    );
    rect.is_positive_finite().then_some(rect)
}

fn overlaps_with_gap(candidate: CanvasRect, other: CanvasRect, gap: f32) -> Option<bool> {
    let expanded = other.expand(gap)?;
    let cmax = candidate.checked_max()?;
    let omax = expanded.checked_max()?;
    Some(
        candidate.origin.x < omax.x
            && cmax.x > expanded.origin.x
            && candidate.origin.y < omax.y
            && cmax.y > expanded.origin.y,
    )
}

fn shift_out(
    center: CanvasPoint,
    size: CanvasSize,
    other: CanvasRect,
    direction: LayoutDirection,
    gap: f32,
) -> Option<CanvasPoint> {
    let expanded = other.expand(gap)?;
    let emax = expanded.checked_max()?;
    let mut next = match direction {
        LayoutDirection::TopToBottom => {
            let y = checked_f32(f64::from(emax.y) + f64::from(size.height) * 0.5)?;
            CanvasPoint::new(center.x, y)
        }
        LayoutDirection::BottomToTop => {
            let y = checked_f32(f64::from(expanded.origin.y) - f64::from(size.height) * 0.5)?;
            CanvasPoint::new(center.x, y)
        }
        LayoutDirection::LeftToRight => {
            let x = checked_f32(f64::from(emax.x) + f64::from(size.width) * 0.5)?;
            CanvasPoint::new(x, center.y)
        }
        LayoutDirection::RightToLeft => {
            let x = checked_f32(f64::from(expanded.origin.x) - f64::from(size.width) * 0.5)?;
            CanvasPoint::new(x, center.y)
        }
    };

    for _ in 0..4 {
        let rect = rect_from_center(next, size)?;
        if !overlaps_with_gap(rect, other, gap)? {
            break;
        }
        match direction {
            LayoutDirection::TopToBottom => next.y = next.y.next_up(),
            LayoutDirection::BottomToTop => next.y = next.y.next_down(),
            LayoutDirection::LeftToRight => next.x = next.x.next_up(),
            LayoutDirection::RightToLeft => next.x = next.x.next_down(),
        }
        if !next.is_finite() {
            return None;
        }
    }
    Some(next)
}
