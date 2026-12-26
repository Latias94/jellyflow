use crate::geometry::CanvasPoint;
use crate::model::{EdgeRoute, HandlePosition};

use super::anchors::handle_dir;
use super::path::{edge_center_label, polyline_midpoint_label, translate_checked};
use super::{EdgeEndpointPosition, EdgePath, PathCommand};

/// Opposing normals need room for the shared stem and a non-degenerate child leg.
pub(crate) fn fork_endpoints_compatible(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    spine_offset: f32,
) -> bool {
    let dir = handle_dir(source.position);
    let span = target.point - source.point;
    source.position.opposite() == target.position
        && span.x * dir.x + span.y * dir.y > spine_offset + 1e-3
}

/// Paint-only contribution of one branch before sibling aggregation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SharedTrunkPart {
    ForkStemAndSpine {
        stem: Option<(CanvasPoint, CanvasPoint)>,
        junction: CanvasPoint,
        spine_end: Option<CanvasPoint>,
    },
    OrganicStem {
        start: CanvasPoint,
        junction: CanvasPoint,
        stem_offset: f32,
    },
    OutlineRail {
        top: CanvasPoint,
        bottom: CanvasPoint,
    },
}
impl SharedTrunkPart {
    pub(crate) fn bounds(self) -> Option<crate::CanvasRect> {
        let (a, b) = match self {
            Self::ForkStemAndSpine {
                stem,
                junction,
                spine_end,
            } => (
                stem.map_or(junction, |s| s.0),
                spine_end.unwrap_or(junction),
            ),
            Self::OrganicStem {
                start, junction, ..
            } => (start, junction),
            Self::OutlineRail { top, bottom } => (top, bottom),
        };
        crate::CanvasRect::from_points(a, b)
    }
}
/// The shared parent stem and the independently interactive child path.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ForkSpineSegments {
    pub trunk_segment: Option<SharedTrunkPart>,
    pub branch_path: EdgePath,
}

/// Splits at a target-independent junction so every child on a wing shares the same stem.
#[must_use]
pub fn fork_spine_segments(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    spine_offset: f32,
    border_radius: f32,
) -> Option<ForkSpineSegments> {
    fork_into(
        source,
        target,
        spine_offset,
        border_radius,
        EdgePath::empty(),
    )
}
fn fork_into(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    spine_offset: f32,
    border_radius: f32,
    mut branch_path: EdgePath,
) -> Option<ForkSpineSegments> {
    if !source.point.is_finite()
        || !target.point.is_finite()
        || !(EdgeRoute::ForkSpine {
            spine_offset,
            border_radius,
        })
        .is_valid()
    {
        return None;
    }
    let junction = translate_checked(source.point, handle_dir(source.position), spine_offset)?;
    let elbow = match source.position {
        HandlePosition::Left | HandlePosition::Right => {
            CanvasPoint::new(junction.x, target.point.y)
        }
        HandlePosition::Top | HandlePosition::Bottom => {
            CanvasPoint::new(target.point.x, junction.y)
        }
    };
    let points = [junction, elbow, target.point];
    branch_path.label = polyline_midpoint_label(&points)?;
    super::path::rounded_path_into(&points, border_radius, &mut branch_path.commands)?;
    branch_path.is_finite().then_some(ForkSpineSegments {
        trunk_segment: (source.point != junction).then_some(SharedTrunkPart::ForkStemAndSpine {
            stem: Some((source.point, junction)),
            junction,
            spine_end: None,
        }),
        branch_path,
    })
}

/// The public split retains the complete path from the junction for standalone
/// callers. In the canvas the straight run along the spine is paint-only too.
/// Keep the rounded elbow and outgoing leg as the child-specific hit path.
pub(crate) fn refill_fork(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    offset: f32,
    radius: f32,
    path: EdgePath,
) -> Option<ForkSpineSegments> {
    let mut split = fork_into(source, target, offset, radius, path)?;
    let junction = translate_checked(source.point, handle_dir(source.position), offset)?;
    let path = &mut split.branch_path;
    if let Some(&PathCommand::LineTo(end)) = path.commands.get(1) {
        let along_spine = match source.position {
            HandlePosition::Left | HandlePosition::Right => end.x == junction.x,
            HandlePosition::Top | HandlePosition::Bottom => end.y == junction.y,
        };
        // If the target lies on the spine there is no exclusive leg. A
        // MoveTo alone contributes paint bounds but no hit or cut segments.
        if along_spine {
            path.commands.remove(0);
            path.commands[0] = PathCommand::MoveTo(end);
            path.label = edge_center_label(end, target.point)?;
            // A zero offset still needs a junction for the paint-only spine.
            if end != junction {
                split.trunk_segment = Some(SharedTrunkPart::ForkStemAndSpine {
                    stem: (junction != source.point).then_some((source.point, junction)),
                    junction,
                    spine_end: Some(end),
                });
            }
        }
    }
    Some(split)
}

/// Returns the complete path for a standalone fork connector.
#[must_use]
pub fn fork_spine_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    spine_offset: f32,
    border_radius: f32,
) -> Option<EdgePath> {
    let ForkSpineSegments {
        trunk_segment,
        mut branch_path,
    } = fork_spine_segments(source, target, spine_offset, border_radius)?;
    if let Some(SharedTrunkPart::ForkStemAndSpine {
        stem: Some((start, junction)),
        ..
    }) = trunk_segment
    {
        branch_path.commands[0] = PathCommand::LineTo(junction);
        branch_path.commands.insert(0, PathCommand::MoveTo(start));
    }
    Some(branch_path)
}
