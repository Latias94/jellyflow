use std::cmp::Ordering;
use std::collections::BTreeMap;

use jellyflow::{CanvasRect, CanvasSize, HierarchicalSpatialIndex, NodeId};

use crate::projection::{
    Centers, CoordinateFrame, Placements, Point64, PreparedInput, PreparedNode, checked_f32,
    placements_from_centers, rect_at_center,
};
use crate::work::WorkBudget;
use crate::{LayoutDirection, LayoutError};

#[derive(Debug, Clone, Copy)]
struct NodeInfo {
    size: CanvasSize,
    current_center: Point64,
    pinned: bool,
}

pub(crate) fn run(input: &PreparedInput, work: &mut WorkBudget) -> Result<Placements, LayoutError> {
    let centers = resolve_overlaps(
        input
            .nodes
            .iter()
            .copied()
            .map(|node| input.pin_anchor(node)),
        input.spacing.nodesep,
        input.direction,
        |_| input.direction,
        work,
    )?;
    let mut placements = placements_from_centers(
        centers,
        &input.edges,
        CoordinateFrame::PreserveCanvasCoordinates,
    )?;
    placements.keep_pins = true;
    Ok(placements)
}

pub(crate) fn resolve_overlaps(
    nodes: impl ExactSizeIterator<Item = PreparedNode>,
    gap: f32,
    direction: LayoutDirection,
    push_direction: impl Fn(NodeId) -> LayoutDirection,
    work: &mut WorkBudget,
) -> Result<Centers, LayoutError> {
    let count = nodes.len();
    work.charge(count)?;
    let infos: BTreeMap<NodeId, NodeInfo> = nodes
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

    let mut order: Vec<NodeId> = infos.keys().copied().collect();
    order.sort_by(|left, right| compare_nodes(&infos, *left, *right, direction));

    let mut placements = Centers::with_capacity(count);
    let mut placed_rects: BTreeMap<NodeId, CanvasRect> = BTreeMap::new();
    let mut spatial: HierarchicalSpatialIndex<NodeId> = HierarchicalSpatialIndex::default();

    for node in order {
        let info = infos[&node];
        let center = if info.pinned {
            info.current_center
        } else {
            resolve_center(
                node,
                info,
                &placed_rects,
                &spatial,
                (gap, push_direction(node)),
                work,
            )?
        };
        let rect =
            rect_at_center(center, info.size).ok_or(LayoutError::InvalidNodeGeometry(node))?;
        let expanded = rect
            .expand(gap)
            .ok_or(LayoutError::InvalidNodeGeometry(node))?;
        placements.insert(node, center);
        placed_rects.insert(node, rect);
        spatial.upsert(node, expanded);
    }

    Ok(placements)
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
    (gap, direction): (f32, LayoutDirection),
    work: &mut WorkBudget,
) -> Result<Point64, LayoutError> {
    let mut center = info.current_center;
    let max_shifts = placed_rects.len() * 2 + 2;
    for attempt in 0..=max_shifts {
        work.charge(1)?;
        let rect =
            rect_at_center(center, info.size).ok_or(LayoutError::InvalidNodeGeometry(node))?;
        let candidates = spatial.query_rect(rect);
        work.charge(candidates.len())?;

        // Jump past the FARTHEST colliding rect along `direction` so stacked nodes resolve in
        // near-linear time instead of stepping one colliding neighbor per pass.
        let mut farthest_shift: Option<Point64> = None;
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
    mut center: Point64,
    size: CanvasSize,
    other: CanvasRect,
    direction: LayoutDirection,
    gap: f32,
) -> Option<Point64> {
    let expanded = other.expand(gap)?;
    let emax = expanded.checked_max()?;
    let (axis, edge, extent, sign) = match direction {
        LayoutDirection::TopToBottom => (&mut center.y, emax.y, size.height, 1.0),
        LayoutDirection::BottomToTop => (&mut center.y, expanded.origin.y, size.height, -1.0),
        LayoutDirection::LeftToRight => (&mut center.x, emax.x, size.width, 1.0),
        LayoutDirection::RightToLeft => (&mut center.x, expanded.origin.x, size.width, -1.0),
    };
    *axis = f64::from(edge) + f64::from(extent) * 0.5 * sign;

    for _ in 0..4 {
        let rect = rect_at_center(center, size)?;
        if !overlaps_with_gap(rect, other, gap)? {
            break;
        }
        let axis = match direction {
            LayoutDirection::TopToBottom | LayoutDirection::BottomToTop => &mut center.y,
            _ => &mut center.x,
        };
        let rounded = checked_f32(*axis)?;
        *axis = f64::from(if sign > 0.0 {
            rounded.next_up()
        } else {
            rounded.next_down()
        });
    }
    center.is_finite().then_some(center)
}
