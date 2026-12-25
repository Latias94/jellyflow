use crate::geometry::CanvasPoint;
use crate::model::EdgeRoute;

use super::anchors::{Axis, handle_dir};
use super::path::{add_checked, translate_checked};
use super::{EdgeEndpointPosition, EdgePath, EdgePosition, resolve_edge_path};

#[must_use]
pub fn orthogonal_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    offset: f32,
    step_position: f32,
    center: Option<CanvasPoint>,
) -> Option<EdgePath> {
    resolve_edge_path(
        EdgeRoute::Orthogonal {
            offset,
            step_position,
            center,
        },
        EdgePosition { source, target },
    )
}

#[must_use]
pub fn smoothstep_edge_path(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    offset: f32,
    step_position: f32,
    border_radius: f32,
    center: Option<CanvasPoint>,
) -> Option<EdgePath> {
    resolve_edge_path(
        EdgeRoute::SmoothStep {
            offset,
            step_position,
            border_radius,
            center,
        },
        EdgePosition { source, target },
    )
}

pub(super) fn plan_orthogonal_points_stack(
    source: EdgeEndpointPosition,
    target: EdgeEndpointPosition,
    offset: f32,
    step_position: f32,
    center: Option<CanvasPoint>,
) -> Option<([CanvasPoint; 7], usize, CanvasPoint)> {
    if !source.point.is_finite() || !target.point.is_finite() {
        return None;
    }
    let offset = if offset.is_finite() && offset >= 0.0 {
        offset
    } else {
        EdgeRoute::DEFAULT_ORTHOGONAL_OFFSET
    };
    let step_position = if step_position.is_finite() {
        step_position.clamp(0.0, 1.0)
    } else {
        EdgeRoute::DEFAULT_STEP_POSITION
    };
    let center = center.filter(|p| p.is_finite());

    let source_dir = handle_dir(source.position);
    let target_dir = handle_dir(target.position);
    let source_gap = translate_checked(source.point, source_dir, offset)?;
    let target_gap = translate_checked(target.point, target_dir, offset)?;
    let axis = Axis::for_handle(source.position);
    let route_dir = if coord(source_gap, axis) < coord(target_gap, axis) {
        1.0
    } else {
        -1.0
    };

    let mut source_gap_offset = CanvasPoint::default();
    let mut target_gap_offset = CanvasPoint::default();
    let mut intermediate = [CanvasPoint::default(); 3];
    let inter_len;
    let label_point;

    if coord(source_dir, axis) * coord(target_dir, axis) == -1.0 {
        let center_axis = center.map_or_else(
            || {
                coord(
                    super::path::interpolate_f64(source_gap, target_gap, f64::from(step_position)),
                    axis,
                )
            },
            |c| coord(c, axis),
        );
        let center_cross = center.map_or_else(
            || {
                coord(
                    super::path::interpolate_f64(source_gap, target_gap, 0.5),
                    axis.opposite(),
                )
            },
            |c| coord(c, axis.opposite()),
        );
        label_point = point_from_axes(axis, center_axis, center_cross);
        let split_along = [
            point_from_axes(axis, center_axis, coord(source_gap, axis.opposite())),
            point_from_axes(axis, center_axis, coord(target_gap, axis.opposite())),
        ];
        let split_across = [
            point_from_axes(axis, coord(source_gap, axis), center_cross),
            point_from_axes(axis, coord(target_gap, axis), center_cross),
        ];
        let pair = if coord(source_dir, axis) == route_dir {
            split_along
        } else {
            split_across
        };
        intermediate[0] = pair[0];
        intermediate[1] = pair[1];
        inter_len = 2;
    } else {
        let src_axis_tgt_cross = point_from_axes(
            axis,
            coord(source_gap, axis),
            coord(target_gap, axis.opposite()),
        );
        let tgt_axis_src_cross = point_from_axes(
            axis,
            coord(target_gap, axis),
            coord(source_gap, axis.opposite()),
        );
        let mut bend = if coord(source_dir, axis) == route_dir {
            tgt_axis_src_cross
        } else {
            src_axis_tgt_cross
        };

        if source.position == target.position {
            let distance = (coord(source.point, axis) - coord(target.point, axis)).abs();
            if distance <= offset {
                let gap = (offset - 1.0).min(offset - distance).max(0.0);
                if coord(source_dir, axis) == route_dir {
                    set_coord(
                        &mut source_gap_offset,
                        axis,
                        if coord(source_gap, axis) > coord(source.point, axis) {
                            -gap
                        } else {
                            gap
                        },
                    );
                } else {
                    set_coord(
                        &mut target_gap_offset,
                        axis,
                        if coord(target_gap, axis) > coord(target.point, axis) {
                            -gap
                        } else {
                            gap
                        },
                    );
                }
            }
        } else if Axis::for_handle(target.position) != axis {
            let cross = axis.opposite();
            let same_dir = coord(source_dir, axis) == coord(target_dir, cross);
            let sc = coord(source_gap, cross);
            let tc = coord(target_gap, cross);
            let flip = (coord(source_dir, axis) == 1.0
                && ((!same_dir && sc > tc) || (same_dir && sc < tc)))
                || (coord(source_dir, axis) != 1.0
                    && ((!same_dir && sc < tc) || (same_dir && sc > tc)));
            if flip {
                bend = src_axis_tgt_cross;
            }
        }

        let adj_src = add_checked(source_gap, source_gap_offset)?;
        let adj_tgt = add_checked(target_gap, target_gap_offset)?;
        if let Some(custom) = center {
            if source.position == target.position {
                let along = coord(custom, axis);
                intermediate[0] = point_from_axes(axis, along, coord(adj_src, axis.opposite()));
                intermediate[1] = point_from_axes(axis, along, coord(adj_tgt, axis.opposite()));
                inter_len = 2;
                label_point = point_from_axes(
                    axis,
                    along,
                    coord(
                        super::path::interpolate_f64(adj_src, adj_tgt, 0.5),
                        axis.opposite(),
                    ),
                );
            } else {
                intermediate[0] =
                    point_from_axes(axis, coord(custom, axis), coord(adj_src, axis.opposite()));
                intermediate[1] = custom;
                intermediate[2] =
                    point_from_axes(axis, coord(adj_tgt, axis), coord(custom, axis.opposite()));
                inter_len = 3;
                label_point = custom;
            }
        } else {
            bend = if bend == src_axis_tgt_cross {
                point_from_axes(axis, coord(adj_src, axis), coord(adj_tgt, axis.opposite()))
            } else {
                point_from_axes(axis, coord(adj_tgt, axis), coord(adj_src, axis.opposite()))
            };
            intermediate[0] = bend;
            inter_len = 1;

            let axis_dist = (coord(adj_src, axis) - coord(bend, axis))
                .abs()
                .max((coord(adj_tgt, axis) - coord(bend, axis)).abs());
            let cross_dist = (coord(adj_src, axis.opposite()) - coord(bend, axis.opposite()))
                .abs()
                .max((coord(adj_tgt, axis.opposite()) - coord(bend, axis.opposite())).abs());
            label_point = if axis_dist >= cross_dist {
                point_from_axes(
                    axis,
                    coord(super::path::interpolate_f64(adj_src, adj_tgt, 0.5), axis),
                    coord(bend, axis.opposite()),
                )
            } else {
                point_from_axes(
                    axis,
                    coord(bend, axis),
                    coord(
                        super::path::interpolate_f64(adj_src, adj_tgt, 0.5),
                        axis.opposite(),
                    ),
                )
            };
        }
    }

    let adj_src = add_checked(source_gap, source_gap_offset)?;
    let adj_tgt = add_checked(target_gap, target_gap_offset)?;
    let mut points = [CanvasPoint::default(); 7];
    let mut len = 0usize;
    let mut push = |p: CanvasPoint| {
        if len == 0 || points[len - 1] != p {
            points[len] = p;
            len += 1;
        }
    };
    push(source.point);
    if inter_len > 0 && intermediate[0] != adj_src {
        push(adj_src);
    }
    for &point in &intermediate[..inter_len] {
        push(point);
    }
    push(adj_tgt);
    push(target.point);
    (label_point.is_finite() && points[..len].iter().all(|p| p.is_finite())).then_some((
        points,
        len,
        label_point,
    ))
}

pub(super) fn coord(p: CanvasPoint, axis: Axis) -> f32 {
    match axis {
        Axis::X => p.x,
        Axis::Y => p.y,
    }
}

fn set_coord(p: &mut CanvasPoint, axis: Axis, val: f32) {
    match axis {
        Axis::X => p.x = val,
        Axis::Y => p.y = val,
    }
}

fn point_from_axes(axis: Axis, along: f32, across: f32) -> CanvasPoint {
    match axis {
        Axis::X => CanvasPoint::new(along, across),
        Axis::Y => CanvasPoint::new(across, along),
    }
}
