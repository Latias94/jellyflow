use crate::geometry::CanvasPoint;
use crate::model::{EdgeRoute, HandlePosition};

use super::anchors::{Axis, handle_dir};
use super::orthogonal::coord;
use super::parallel::chord_normal;
use super::path::{
    add_checked, edge_center_label, interpolate_f64, polyline_midpoint_label, translate_checked,
};
use super::{
    EdgeEndpointPosition, EdgePath, EdgePathLabel, EdgePosition, PathCommand, fork_spine_edge_path,
};

// The scratch never escapes the builder or spans a host callback. Both buffers
// retain capacity across parallel offsets and arbitrary waypoint translations.
thread_local! {
    static POINTS: std::cell::RefCell<(Vec<CanvasPoint>, Vec<CanvasPoint>)> =
        const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
}

pub(crate) fn refill_route(
    mut path: EdgePath,
    route: EdgeRoute,
    ends: EdgePosition,
    waypoints: &[CanvasPoint],
    delta: Option<CanvasPoint>,
    lane: f64,
) -> Option<EdgePath> {
    let EdgePosition { source, target } = ends;
    let (a, b) = (source.point, target.point);
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let lane = if lane.is_finite() && (lane.abs() > 1e-3 || matches!(route, EdgeRoute::Arc { .. }))
    {
        lane
    } else {
        0.
    };
    let offset = lane as f32;
    if matches!(
        route,
        EdgeRoute::ForkSpine { .. } | EdgeRoute::Polyline { .. }
    ) && !route.is_valid()
    {
        return None;
    }
    let translated = || {
        waypoints
            .iter()
            .copied()
            .map(|p| delta.map_or(p, |d| p + d))
            .filter(|p| p.is_finite())
    };
    let explicit = translated().next().is_some();
    if explicit
        || matches!(
            route,
            EdgeRoute::Polyline { .. }
                | EdgeRoute::Orthogonal { .. }
                | EdgeRoute::SmoothStep { .. }
        )
    {
        POINTS.with_borrow_mut(|(points, shifted)| {
            points.clear();
            let mut bend = None;
            if !explicit
                && let EdgeRoute::Orthogonal {
                    offset,
                    step_position,
                    center,
                }
                | EdgeRoute::SmoothStep {
                    offset,
                    step_position,
                    center,
                    ..
                } = route
            {
                let (raw, n, label) = super::orthogonal::plan_orthogonal_points_stack(
                    source,
                    target,
                    offset,
                    step_position,
                    center,
                )?;
                points.extend_from_slice(&raw[..n]);
                bend = Some(label);
            } else {
                points.push(a);
                for p in translated() {
                    super::path::push_distinct(points, p);
                }
                super::path::push_distinct(points, b);
                if points.len() == 1 {
                    points.push(b);
                }
            }
            if offset != 0. {
                super::parallel::offset_into(
                    points,
                    shifted,
                    offset,
                    route.is_orthogonal_step(),
                    bend.as_mut(),
                )?;
            }
            path.label = if let Some(point) = bend {
                EdgePathLabel {
                    point,
                    offset_x: (point.x - a.x).abs().min(f32::MAX),
                    offset_y: (point.y - a.y).abs().min(f32::MAX),
                }
            } else {
                polyline_midpoint_label(points)?
            };
            let radius = match route {
                EdgeRoute::SmoothStep { border_radius, .. }
                | EdgeRoute::ForkSpine { border_radius, .. }
                | EdgeRoute::Polyline { border_radius } => border_radius,
                EdgeRoute::Straight
                | EdgeRoute::Orthogonal { .. }
                | EdgeRoute::Arc { .. }
                | EdgeRoute::Bezier { .. }
                | EdgeRoute::MindmapBranch { .. } => 0.,
            };
            if radius != 0. {
                super::path::rounded_path_into(points, radius, &mut path.commands)?;
            } else {
                path.commands.clear();
                path.commands.push(PathCommand::MoveTo(points[0]));
                path.commands
                    .extend(points[1..].iter().copied().map(PathCommand::LineTo));
            }
            Some(())
        })?;
    } else {
        match route {
            EdgeRoute::Straight if offset != 0. => {
                refill_offset_curve(source, target, offset, &mut path)?
            }
            EdgeRoute::Straight => {
                path.commands.clear();
                path.commands
                    .extend([PathCommand::MoveTo(a), PathCommand::LineTo(b)]);
                path.label = edge_center_label(a, b)?;
            }
            EdgeRoute::Bezier { curvature, center } => refill_bezier_path_with_offset(
                source, target, curvature, center, offset, &mut path,
            )?,
            EdgeRoute::Arc { curvature, center } => {
                refill_arc_path(ends, curvature, center, &mut path, lane)?
            }
            EdgeRoute::MindmapBranch {
                curvature,
                underline,
            } => refill_branch(source, target, curvature, underline, offset, &mut path)?,
            EdgeRoute::ForkSpine {
                spine_offset,
                border_radius,
            } => return fork_spine_edge_path(source, target, spine_offset, border_radius),
            EdgeRoute::Polyline { .. }
            | EdgeRoute::Orthogonal { .. }
            | EdgeRoute::SmoothStep { .. } => unreachable!("point routes are handled above"),
        }
    }
    path.is_finite().then_some(path)
}
/// Resolves an [`EdgeRoute`] into a concrete [`EdgePath`].
#[must_use]
pub fn resolve_edge_path(route: EdgeRoute, endpoints: EdgePosition) -> Option<EdgePath> {
    resolve_edge_path_ex(route, endpoints, &[], 0.0)
}

/// Resolves an [`EdgeRoute`] with optional `waypoints` and perpendicular `parallel_offset` (in
/// canvas units) used to visually separate parallel edges connecting the same pair of nodes.
#[must_use]
pub fn resolve_edge_path_ex(
    route: EdgeRoute,
    endpoints: EdgePosition,
    waypoints: &[CanvasPoint],
    parallel_offset: f32,
) -> Option<EdgePath> {
    let offset = if parallel_offset.is_finite() && parallel_offset.abs() > 1e-3 {
        parallel_offset
    } else {
        0.0
    };
    let mut path = refill_route(
        EdgePath::empty(),
        route,
        endpoints,
        waypoints,
        None,
        f64::from(offset),
    )?;
    if matches!(route, EdgeRoute::Polyline { .. }) && super::path::has_rounding(&path) {
        let flat = super::flatten_edge_path(&path, Default::default()).ok()?;
        path.recenter_rounded(&flat, endpoints.source.point)?;
    }
    Some(path)
}

#[must_use]
pub fn straight_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
) -> Option<EdgePath> {
    let label = edge_center_label(source.point, target.point)?;
    Some(EdgePath {
        commands: vec![
            PathCommand::MoveTo(source.point),
            PathCommand::LineTo(target.point),
        ],
        label,
    })
}

pub(crate) fn refill_arc_path(
    endpoints: EdgePosition,
    curvature: f32,
    center: Option<CanvasPoint>,
    path: &mut EdgePath,
    offset: f64,
) -> Option<()> {
    if !EdgeRoute::arc(curvature).with_center(center).is_valid() {
        return None;
    }
    let from = endpoints.source.point;
    let to = endpoints.target.point;
    path.commands.clear();
    if let Some(mid) = center.filter(|p| p.is_finite()) {
        // Degree elevation of the unique quadratic Bezier passing through `mid` at t = 0.5:
        // Q = 2 * mid - 0.5 * (from + to).
        let elevate = |a: f32, b: f32, m: f32| {
            let (a, b, m) = (f64::from(a), f64::from(b), f64::from(m));
            let q = 2.0 * m - 0.5 * (a + b);
            (
                (a + (2.0 / 3.0) * (q - a)) as f32,
                (b + (2.0 / 3.0) * (q - b)) as f32,
            )
        };
        let (x1, x2) = elevate(from.x, to.x, mid.x);
        let (y1, y2) = elevate(from.y, to.y, mid.y);
        path.commands.push(PathCommand::MoveTo(from));
        path.commands.push(PathCommand::CubicTo {
            control1: CanvasPoint::new(x1, y1),
            control2: CanvasPoint::new(x2, y2),
            to,
        });
        path.label = EdgePathLabel {
            point: mid,
            offset_x: (mid.x - from.x).abs(),
            offset_y: (mid.y - from.y).abs(),
        };
        return path.is_finite().then_some(());
    }
    let dx = f64::from(to.x) - f64::from(from.x);
    let dy = f64::from(to.y) - f64::from(from.y);
    let length = dx.hypot(dy);
    if length <= 1e-4 {
        let label = edge_center_label(from, to)?;
        path.commands.push(PathCommand::MoveTo(from));
        path.commands.push(PathCommand::LineTo(to));
        path.label = label;
        return path.is_finite().then_some(());
    }
    let bulge = f64::from(curvature) * length + 2.0 * offset;
    let coordinate = |a: f32, b: f32, normal: f64| {
        let (a, b) = (f64::from(a), f64::from(b));
        let mid = (a + b) * 0.5;
        let q = mid + normal * bulge;
        (
            (a + (2.0 / 3.0) * (q - a)) as f32,
            (b + (2.0 / 3.0) * (q - b)) as f32,
            (mid + 0.5 * normal * bulge) as f32,
        )
    };
    let (x1, x2, x) = coordinate(from.x, to.x, -dy / length);
    let (y1, y2, y) = coordinate(from.y, to.y, dx / length);
    path.commands.push(PathCommand::MoveTo(from));
    path.commands.push(PathCommand::CubicTo {
        control1: CanvasPoint::new(x1, y1),
        control2: CanvasPoint::new(x2, y2),
        to,
    });
    path.label = EdgePathLabel {
        point: CanvasPoint::new(x, y),
        offset_x: (x - from.x).abs(),
        offset_y: (y - from.y).abs(),
    };
    path.is_finite().then_some(())
}

fn refill_offset_curve(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    parallel_offset: f32,
    path: &mut EdgePath,
) -> Option<()> {
    if !source.point.is_finite() || !target.point.is_finite() {
        return None;
    }
    let normal = chord_normal(source.point, target.point);
    let c1 = source
        .point
        .lerp(target.point, 1.0 / 3.0)
        .offset(normal.scale(parallel_offset));
    let c2 = source
        .point
        .lerp(target.point, 2.0 / 3.0)
        .offset(normal.scale(parallel_offset));
    let label = bezier_label(source.point, c1, c2, target.point)?;
    path.label = label;
    path.commands.clear();
    path.commands.extend([
        PathCommand::MoveTo(source.point),
        PathCommand::CubicTo {
            control1: c1,
            control2: c2,
            to: target.point,
        },
    ]);
    Some(())
}

#[must_use]
pub fn bezier_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    curvature: f32,
) -> Option<EdgePath> {
    let mut path = EdgePath::empty();
    refill_bezier_path_with_offset(source, target, curvature, None, 0., &mut path)?;
    Some(path)
}

fn refill_bezier_path_with_offset(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    curvature: f32,
    center: Option<CanvasPoint>,
    parallel_offset: f32,
    path: &mut EdgePath,
) -> Option<()> {
    if !source.point.is_finite() || !target.point.is_finite() {
        return None;
    }
    let curvature = if curvature.is_finite() && curvature >= 0.0 {
        curvature
    } else {
        EdgeRoute::DEFAULT_BEZIER_CURVATURE
    };
    let mut control1 =
        control_with_curvature(source.position, source.point, target.point, curvature);
    let mut control2 =
        control_with_curvature(target.position, target.point, source.point, curvature);
    path.commands.clear();
    if let Some(mid) = center.filter(|p| p.is_finite()) {
        // Shift both cubic controls by (4/3) * (mid - M0) so B(0.5) passes 1:1 through `mid`
        // while keeping smooth relative handle spacing. If that shift would invert either
        // fixed handle behind its card border, route a C1 two-segment cubic through `mid`
        // that honors both outward port tangents and passes through `mid` exactly.
        let m0 = bezier_label(source.point, control1, control2, target.point)?.point;
        let shift = CanvasPoint::new((mid.x - m0.x) * (4.0 / 3.0), (mid.y - m0.y) * (4.0 / 3.0));
        let shifted1 = control1.offset(shift);
        let shifted2 = control2.offset(shift);
        let n0 = handle_dir(source.position);
        let n1 = handle_dir(target.position);
        let dot =
            |a: CanvasPoint, b: CanvasPoint, n: CanvasPoint| (a.x - b.x) * n.x + (a.y - b.y) * n.y;
        let keeps_source_outward = dot(shifted1, source.point, n0) >= 0.0;
        let keeps_target_outward = dot(shifted2, target.point, n1) >= 0.0;
        if keeps_source_outward && keeps_target_outward {
            control1 = shifted1;
            control2 = shifted2;
        } else {
            let d0 = source.point.distance_to(mid);
            let d1 = mid.distance_to(target.point);
            let chord_dx = target.point.x - source.point.x;
            let chord_dy = target.point.y - source.point.y;
            let chord_len = chord_dx.hypot(chord_dy);
            let dir = if chord_len > 1e-3 {
                CanvasPoint::new(chord_dx / chord_len, chord_dy / chord_len)
            } else {
                let mdx = mid.x - source.point.x;
                let mdy = mid.y - source.point.y;
                let mlen = mdx.hypot(mdy);
                if mlen > 1e-3 {
                    CanvasPoint::new(-mdy / mlen, mdx / mlen)
                } else {
                    CanvasPoint::new(1.0, 0.0)
                }
            };
            let clamped = curvature.clamp(0.25, 2.0);
            let h0 = (d0 * 0.45).max(16.0 * clamped);
            let h1 = (d1 * 0.45).max(16.0 * clamped);
            let m_handle = (d0.min(d1) * 0.35).clamp(8.0, 120.0);
            let a1 = source.point.offset(n0.scale(h0));
            let a2 = mid.offset(dir.scale(-m_handle));
            let b1 = mid.offset(dir.scale(m_handle));
            let b2 = target.point.offset(n1.scale(h1));
            path.commands.push(PathCommand::MoveTo(source.point));
            path.commands.push(PathCommand::CubicTo {
                control1: a1,
                control2: a2,
                to: mid,
            });
            path.commands.push(PathCommand::CubicTo {
                control1: b1,
                control2: b2,
                to: target.point,
            });
            path.label = EdgePathLabel {
                point: mid,
                offset_x: (mid.x - source.point.x).abs(),
                offset_y: (mid.y - source.point.y).abs(),
            };
            return path.is_finite().then_some(());
        }
    } else if parallel_offset.abs() > 1e-3 {
        let normal = chord_normal(source.point, target.point).scale(parallel_offset * 1.35);
        control1 = control1.offset(normal);
        control2 = control2.offset(normal);
    }
    let label = bezier_label(source.point, control1, control2, target.point)?;
    path.commands.push(PathCommand::MoveTo(source.point));
    path.commands.push(PathCommand::CubicTo {
        control1,
        control2,
        to: target.point,
    });
    path.label = label;
    path.is_finite().then_some(())
}

/// Organic mindmap S-curve branch connector between parent and child cards.
#[must_use]
pub fn mindmap_branch_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    curvature: f32,
    underline: bool,
) -> Option<EdgePath> {
    let mut path = EdgePath::empty();
    refill_branch(source, target, curvature, underline, 0., &mut path)?;
    Some(path)
}
fn refill_branch(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    curvature: f32,
    underline: bool,
    offset: f32,
    path: &mut EdgePath,
) -> Option<()> {
    if !source.point.is_finite() || !target.point.is_finite() {
        return None;
    }
    let c = if curvature.is_finite() {
        curvature.clamp(0.05, 0.95)
    } else {
        EdgeRoute::DEFAULT_MINDMAP_CURVATURE
    };
    let control = |endpoint: EdgeEndpointPosition, other: CanvasPoint, factor: f32| {
        let axis = Axis::for_handle(endpoint.position);
        let span = (f64::from(coord(other, axis)) - f64::from(coord(endpoint.point, axis)))
            .abs()
            .max(24.0);
        let dir = handle_dir(endpoint.position);
        let shift =
            |p: f32, d: f32| (f64::from(p) + f64::from(d) * span * f64::from(factor)) as f32;
        let point = CanvasPoint::new(
            shift(endpoint.point.x, dir.x),
            shift(endpoint.point.y, dir.y),
        );
        point.is_finite().then_some(point)
    };
    let control1 = control(source, target.point, c)?;
    let control2 = control(target, source.point, 1.0 - c * 0.5)?;
    let commands = &mut path.commands;
    commands.clear();
    commands.push(PathCommand::MoveTo(source.point));
    let label = if offset == 0.0 {
        commands.push(PathCommand::CubicTo {
            control1,
            control2,
            to: target.point,
        });
        bezier_label(source.point, control1, control2, target.point)?
    } else {
        let lerp = |from, to| interpolate_f64(from, to, 0.5);
        let source_control = lerp(source.point, control1);
        let target_control = lerp(control2, target.point);
        let between_controls = lerp(control1, control2);
        let left = lerp(source_control, between_controls);
        let right = lerp(between_controls, target_control);
        let lane = chord_normal(source.point, target.point).scale(offset);
        let point = add_checked(lerp(left, right), lane)?;
        commands.push(PathCommand::CubicTo {
            control1: source_control,
            control2: add_checked(left, lane)?,
            to: point,
        });
        commands.push(PathCommand::CubicTo {
            control1: add_checked(right, lane)?,
            control2: target_control,
            to: target.point,
        });
        EdgePathLabel {
            point,
            offset_x: (point.x - source.point.x).abs(),
            offset_y: (point.y - source.point.y).abs(),
        }
    };
    if underline
        && Axis::for_handle(target.position) == Axis::X
        && let Some(stub) = translate_checked(target.point, handle_dir(target.position), -16.0)
    {
        commands.push(PathCommand::LineTo(stub));
    }
    path.label = label;
    path.is_finite().then_some(())
}

fn bezier_label(
    source: CanvasPoint,
    control1: CanvasPoint,
    control2: CanvasPoint,
    target: CanvasPoint,
) -> Option<EdgePathLabel> {
    let point = CanvasPoint {
        x: source.x * 0.125 + control1.x * 0.375 + control2.x * 0.375 + target.x * 0.125,
        y: source.y * 0.125 + control1.y * 0.375 + control2.y * 0.375 + target.y * 0.125,
    };
    point.is_finite().then_some(EdgePathLabel {
        point,
        offset_x: (point.x - source.x).abs(),
        offset_y: (point.y - source.y).abs(),
    })
}

fn control_with_curvature(
    position: HandlePosition,
    from: CanvasPoint,
    to: CanvasPoint,
    curvature: f32,
) -> CanvasPoint {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    match position {
        HandlePosition::Left => {
            CanvasPoint::new(from.x - control_offset_2d(-dx, dy.abs(), curvature), from.y)
        }
        HandlePosition::Right => {
            CanvasPoint::new(from.x + control_offset_2d(dx, dy.abs(), curvature), from.y)
        }
        HandlePosition::Top => {
            CanvasPoint::new(from.x, from.y - control_offset_2d(-dy, dx.abs(), curvature))
        }
        HandlePosition::Bottom => {
            CanvasPoint::new(from.x, from.y + control_offset_2d(dy, dx.abs(), curvature))
        }
    }
}

/// Computes a C¹-smooth tangent magnitude along the handle's outward axis.
///
/// Unlike legacy fixed `0.5 * dx` curves, `curvature` continuously controls forward tension
/// (`0.0` = crisp straight line, `0.18` = taut Blender wire, `0.50` = fluid Shader/Blueprint
/// noodle, `0.85` = wide organic arc), blends gentle lateral lead-out on steep vertical drops
/// without overshooting short aligned spans, and gracefully sweeps outward on backward U-turns.
fn control_offset_2d(along: f32, across: f32, curvature: f32) -> f32 {
    let c = curvature.clamp(0.0, 2.0);
    if c <= 1e-4 {
        return 0.0;
    }
    if along >= 0.0 {
        let steepness = across / (along + across + 1.0);
        let base = along * (0.15 + 0.70 * c);
        let lead = (across * 0.35 * c).min(96.0 * c) * steepness;
        (base + lead).min((along + across) * 0.75)
    } else {
        (28.0 * c * (-along).sqrt() + 0.22 * across * c).max(28.0 * c)
    }
}
