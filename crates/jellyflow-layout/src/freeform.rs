use std::cmp::Ordering;
use std::collections::BTreeMap;

use jellyflow::{CanvasPoint, CanvasRect, CanvasSize, NodeId};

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
            frame: CoordinateFrame::NormalizeToMargin,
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

    let gap = input.spacing.nodesep.max(24.0);
    let mut order: Vec<NodeId> = infos.keys().copied().collect();
    order.sort_by(|a, b| compare_nodes(&infos, *a, *b, input.direction));

    let mut placements: BTreeMap<NodeId, CanvasPoint> = BTreeMap::new();
    for node in order {
        let info = infos[&node];
        let center = if info.pinned {
            info.current_center
        } else {
            resolve_center(node, info, &infos, &placements, gap, input.direction)?
        };
        placements.insert(node, center);
    }

    let frame = if input.has_pinned_nodes() {
        CoordinateFrame::PreserveCanvasCoordinates
    } else {
        CoordinateFrame::NormalizeToMargin
    };
    placements_from_centers(placements, &input.edges, frame)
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
            LayoutDirection::TopToBottom | LayoutDirection::BottomToTop => l
                .current_center
                .y
                .total_cmp(&r.current_center.y)
                .then_with(|| l.current_center.x.total_cmp(&r.current_center.x)),
            LayoutDirection::LeftToRight | LayoutDirection::RightToLeft => l
                .current_center
                .x
                .total_cmp(&r.current_center.x)
                .then_with(|| l.current_center.y.total_cmp(&r.current_center.y)),
        })
        .then_with(|| left.cmp(&right))
}

fn resolve_center(
    node: NodeId,
    info: NodeInfo,
    infos: &BTreeMap<NodeId, NodeInfo>,
    placements: &BTreeMap<NodeId, CanvasPoint>,
    gap: f32,
    direction: LayoutDirection,
) -> Result<CanvasPoint, LayoutError> {
    let mut center = info.current_center;
    let max_shifts = placements.len();
    for attempt in 0..=max_shifts {
        let rect =
            rect_from_center(center, info.size).ok_or(LayoutError::InvalidNodeGeometry(node))?;
        let mut collision = None;
        for (&placed_id, &placed_center) in placements {
            let other = rect_from_center(placed_center, infos[&placed_id].size)
                .ok_or(LayoutError::InvalidNodeGeometry(placed_id))?;
            if overlaps_with_gap(rect, other, gap).ok_or(LayoutError::InvalidNodeGeometry(node))? {
                collision = Some(other);
                break;
            }
        }
        let Some(other) = collision else {
            return Ok(center);
        };
        if attempt == max_shifts {
            return Err(LayoutError::UnresolvedOverlap(node));
        }
        center = shift_out(center, info.size, other, direction, gap)
            .ok_or(LayoutError::InvalidNodeGeometry(node))?;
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

fn expand_rect(rect: CanvasRect, gap: f32) -> Option<CanvasRect> {
    if !gap.is_finite() || gap < 0.0 {
        return None;
    }
    let out = CanvasRect::new(
        checked_point(
            f64::from(rect.origin.x) - f64::from(gap),
            f64::from(rect.origin.y) - f64::from(gap),
        )?,
        CanvasSize::new(
            checked_f32(f64::from(rect.size.width) + f64::from(gap) * 2.0)?,
            checked_f32(f64::from(rect.size.height) + f64::from(gap) * 2.0)?,
        ),
    );
    out.is_positive_finite().then_some(out)
}

fn overlaps_with_gap(candidate: CanvasRect, other: CanvasRect, gap: f32) -> Option<bool> {
    let expanded = expand_rect(other, gap)?;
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
    let rect = rect_from_center(center, size)?;
    let expanded = expand_rect(other, gap)?;
    let rmax = rect.checked_max()?;
    let emax = expanded.checked_max()?;
    match direction {
        LayoutDirection::TopToBottom => checked_point(
            f64::from(center.x),
            f64::from(center.y) + f64::from(emax.y) - f64::from(rect.origin.y),
        ),
        LayoutDirection::BottomToTop => checked_point(
            f64::from(center.x),
            f64::from(center.y) - (f64::from(rmax.y) - f64::from(expanded.origin.y)),
        ),
        LayoutDirection::LeftToRight => checked_point(
            f64::from(center.x) + f64::from(emax.x) - f64::from(rect.origin.x),
            f64::from(center.y),
        ),
        LayoutDirection::RightToLeft => checked_point(
            f64::from(center.x) - (f64::from(rmax.x) - f64::from(expanded.origin.x)),
            f64::from(center.y),
        ),
    }
}
