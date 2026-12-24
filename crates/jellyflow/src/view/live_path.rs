//! Reuse command and query storage across live frames.
#[cfg(test)]
use crate::{CanvasPoint, EdgeEndpointPosition, HandlePosition, PathCommand};
use crate::{EdgePath, EdgePosition, EdgeRoute};

pub(crate) fn refill_path(
    path: EdgePath,
    route: EdgeRoute,
    ends: EdgePosition,
) -> Option<EdgePath> {
    crate::routing::refill_route(path, route, ends, &[], None, 0.)
}
#[cfg(test)]
fn append_polyline(
    commands: &[PathCommand],
    options: crate::EdgeFlattenOptions,
    out: &mut Vec<crate::EdgePathSegment>,
) -> bool {
    let (flat, curves) = crate::routing::flatten_for_queries(commands, options).unwrap();
    out.extend(flat.segments);
    curves == Default::default()
}
#[test]
fn recycled_paths_match_canonical_commands_and_queries() {
    use HandlePosition::*;
    for source_side in [Left, Right, Top, Bottom] {
        for target_side in [Left, Right, Top, Bottom] {
            for (x, y) in [(0., 0.), (-330., 18.), (78., -409.), (0., 120.)] {
                let source = EdgeEndpointPosition {
                    point: CanvasPoint::default(),
                    position: source_side,
                };
                let target = EdgeEndpointPosition {
                    point: CanvasPoint::new(x, y),
                    position: target_side,
                };
                let ends = EdgePosition { source, target };
                for route in [
                    EdgeRoute::Straight,
                    EdgeRoute::bezier(),
                    EdgeRoute::bezier().with_center(Some(CanvasPoint::new(-40., 90.))),
                    EdgeRoute::arc(0.35),
                    EdgeRoute::arc(0.35).with_center(Some(CanvasPoint::new(60., -50.))),
                    EdgeRoute::orthogonal(),
                    EdgeRoute::orthogonal().with_center(Some(CanvasPoint::new(25., 75.))),
                    EdgeRoute::smooth_step(),
                    EdgeRoute::smooth_step().with_center(Some(CanvasPoint::new(-25., 75.))),
                    EdgeRoute::mindmap_branch(),
                ] {
                    let original = crate::resolve_edge_path(route, ends).unwrap();
                    let recycled = refill_path(original.clone(), route, ends).unwrap();
                    assert_eq!(original, recycled);
                    let flat = crate::routing::refill_flattened_into(
                        &recycled.commands,
                        Default::default(),
                        Default::default(),
                        Default::default(),
                    )
                    .unwrap()
                    .0;
                    assert_eq!(
                        flat,
                        crate::flatten_edge_path(&original, Default::default()).unwrap()
                    );
                }
            }
        }
    }
}

#[test]
fn append_polyline_shares_max_segments_budget_across_multiple_cubics() {
    let commands = [
        PathCommand::MoveTo(CanvasPoint::new(0.0, 0.0)),
        PathCommand::CubicTo {
            control1: CanvasPoint::new(0.0, 400.0),
            control2: CanvasPoint::new(200.0, -400.0),
            to: CanvasPoint::new(200.0, 0.0),
        },
        PathCommand::CubicTo {
            control1: CanvasPoint::new(200.0, 400.0),
            control2: CanvasPoint::new(400.0, -400.0),
            to: CanvasPoint::new(400.0, 0.0),
        },
        PathCommand::LineTo(CanvasPoint::new(450.0, 0.0)),
    ];
    let options = crate::EdgeFlattenOptions {
        max_error: 0.1,
        max_depth: 10,
        max_segments: 6,
    };
    let mut out = Vec::new();
    let precise = append_polyline(&commands, options, &mut out);
    // Budget is exhausted across the two cubics, so append_polyline signals fallback (false)
    // and never exceeds options.max_segments + explicit LineTo count (6 + 1 = 7).
    assert!(!precise);
    assert!(
        out.len() <= options.max_segments + 1,
        "multi-cubic polyline exceeded shared budget: len={}, limit={}",
        out.len(),
        options.max_segments + 1
    );
    let canonical = crate::flatten_commands(&commands, options).unwrap();
    assert_eq!(out, canonical.segments);

    // Tight budget smaller than curve count still gives each cubic 1 segment and requests fallback.
    let tiny = crate::EdgeFlattenOptions {
        max_error: 0.1,
        max_depth: 10,
        max_segments: 1,
    };
    out.clear();
    assert!(!append_polyline(&commands, tiny, &mut out));
    assert_eq!(out.len(), 3); // 2 cubics (1 seg each) + 1 LineTo
    assert_eq!(
        out,
        crate::flatten_commands(&commands, tiny).unwrap().segments
    );
}
