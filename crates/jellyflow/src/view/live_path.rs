//! Refill short live paths in place. More complex paths go through the full router.
use crate::{
    CanvasPoint, EdgeEndpointPosition, EdgePath, EdgePathLabel, EdgePathSegment, EdgePosition,
    EdgeRoute, FlattenedEdgePath, HandlePosition, PathCommand,
};

// Keep the arithmetic identical to the canonical path builder. The differential test
// below covers all handle orientations, including backwards and coincident endpoints.
fn control(
    ep: EdgeEndpointPosition,
    other: CanvasPoint,
    curvature: f32,
    branch: bool,
) -> CanvasPoint {
    use HandlePosition::*;
    let p = ep.point;
    let dx = other.x - p.x;
    let dy = other.y - p.y;
    let (along, across) = match ep.position {
        Left => (-dx, dy.abs()),
        Right => (dx, dy.abs()),
        Top => (-dy, dx.abs()),
        Bottom => (dy, dx.abs()),
    };
    let c = curvature.clamp(0., 2.);
    let extent = if branch {
        along.abs().max(24.) * c
    } else if c <= 1e-4 {
        0.
    } else if along >= 0. {
        let steep = across / (along + across + 1.);
        let lead = (across * 0.35 * c).min(96. * c) * steep;
        (along * (0.15 + 0.70 * c) + lead).min((along + across) * 0.75)
    } else {
        (28. * c * (-along).sqrt() + 0.22 * across * c).max(28. * c)
    };
    match ep.position {
        Left => CanvasPoint::new(p.x - extent, p.y),
        Right => CanvasPoint::new(p.x + extent, p.y),
        Top => CanvasPoint::new(p.x, p.y - extent),
        Bottom => CanvasPoint::new(p.x, p.y + extent),
    }
}

pub(crate) fn refill_path(
    mut path: EdgePath,
    route: EdgeRoute,
    ends: EdgePosition,
) -> Option<EdgePath> {
    let EdgePosition { source, target } = ends;
    let a = source.point;
    let b = target.point;
    path.commands.clear();
    path.commands.push(PathCommand::MoveTo(a));
    path.label = if route == EdgeRoute::Straight {
        path.commands.push(PathCommand::LineTo(b));
        let offset_x = (b.x - a.x).abs() * 0.5;
        let offset_y = (b.y - a.y).abs() * 0.5;
        let point = CanvasPoint::new(
            if b.x < a.x {
                b.x + offset_x
            } else {
                b.x - offset_x
            },
            if b.y < a.y {
                b.y + offset_y
            } else {
                b.y - offset_y
            },
        );
        EdgePathLabel {
            point,
            offset_x,
            offset_y,
        }
    } else {
        let (c1, c2, branch) = match route {
            EdgeRoute::Bezier {
                curvature,
                center: None,
            } if curvature.is_finite() && curvature >= 0. => (curvature, curvature, false),
            EdgeRoute::MindmapBranch {
                curvature,
                underline: false,
            } if curvature.is_finite() => {
                let c = curvature.clamp(0.05, 0.95);
                (c, 1. - c * 0.5, true)
            }
            _ => return None,
        };
        let control1 = control(source, b, c1, branch);
        let control2 = control(target, a, c2, branch);
        path.commands.push(PathCommand::CubicTo {
            control1,
            control2,
            to: b,
        });
        let point = CanvasPoint::new(
            a.x * 0.125 + control1.x * 0.375 + control2.x * 0.375 + b.x * 0.125,
            a.y * 0.125 + control1.y * 0.375 + control2.y * 0.375 + b.y * 0.125,
        );
        EdgePathLabel {
            point,
            offset_x: (point.x - a.x).abs(),
            offset_y: (point.y - a.y).abs(),
        }
    };
    path.is_finite().then_some(path)
}

fn chord_error(p: CanvasPoint, a: CanvasPoint, b: CanvasPoint) -> f32 {
    let x = f64::from(b.x) - f64::from(a.x);
    let y = f64::from(b.y) - f64::from(a.y);
    let px = f64::from(p.x) - f64::from(a.x);
    let py = f64::from(p.y) - f64::from(a.y);
    let length = x * x + y * y;
    let t = if length == 0. {
        0.
    } else {
        ((px * x + py * y) / length).clamp(0., 1.)
    };
    (px - t * x).hypot(py - t * y) as f32
}

// Return false on budget exhaustion so queries can request the router's sparse
// refinement table. Paint retains the bounded polyline at the recursion limit.
fn cubic(
    [a, b, c, d]: [CanvasPoint; 4],
    error: f32,
    depth: u8,
    budget: usize,
    out: &mut Vec<EdgePathSegment>,
) -> bool {
    let flat = chord_error(b, a, d).max(chord_error(c, a, d)) <= error;
    if flat || depth == 0 || budget <= 1 {
        out.push(EdgePathSegment { from: a, to: d });
        return flat;
    }
    let mid = |p: CanvasPoint, q: CanvasPoint| {
        CanvasPoint::new(p.x * 0.5 + q.x * 0.5, p.y * 0.5 + q.y * 0.5)
    };
    let ab = mid(a, b);
    let bc = mid(b, c);
    let cd = mid(c, d);
    let left = mid(ab, bc);
    let right = mid(bc, cd);
    let split = mid(left, right);
    let before = out.len();
    let ok = cubic([a, ab, left, split], error, depth - 1, budget / 2, out);
    cubic(
        [split, right, cd, d],
        error,
        depth - 1,
        budget - (out.len() - before),
        out,
    ) && ok
}

pub(crate) fn append_polyline(
    commands: &[PathCommand],
    options: crate::EdgeFlattenOptions,
    out: &mut Vec<EdgePathSegment>,
) -> bool {
    let mut from = CanvasPoint::default();
    let mut precise = true;
    for &cmd in commands {
        match cmd {
            PathCommand::MoveTo(to) => from = to,
            PathCommand::LineTo(to) => {
                out.push(EdgePathSegment { from, to });
                from = to
            }
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => {
                precise &= cubic(
                    [from, control1, control2, to],
                    options.max_error,
                    options.max_depth,
                    options.max_segments,
                    out,
                );
                from = to
            }
        }
    }
    precise
}

pub(super) fn refill_query(
    path: &EdgePath,
    mut flat: FlattenedEdgePath,
) -> Option<FlattenedEdgePath> {
    flat.segments.clear();
    flat.conservative_bounds = path.conservative_bounds();
    append_polyline(&path.commands, Default::default(), &mut flat.segments).then_some(flat)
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
                    EdgeRoute::mindmap_branch(),
                ] {
                    let original = crate::resolve_edge_path(route, ends).unwrap();
                    let recycled = refill_path(original.clone(), route, ends).unwrap();
                    assert_eq!(original, recycled);
                    let flat = refill_query(&recycled, Default::default()).unwrap();
                    assert_eq!(
                        flat,
                        crate::flatten_edge_path(&original, Default::default()).unwrap()
                    );
                }
            }
        }
    }
}
