use crate::geometry::CanvasPoint;
use crate::model::EdgeRoute;

use super::flatten::distance_to_segment;
use super::path::{add_checked, interpolate_f64, push_distinct};

/// Offsets each leg along its own normal. Right-angle joins keep orthogonal routes on-axis
/// while tapering back to the shared anchors.
pub(super) fn offset_polyline(
    mut points: Vec<CanvasPoint>,
    offset: f32,
    preserve_right_angles: bool,
    mut bend_point: Option<&mut CanvasPoint>,
) -> Option<Vec<CanvasPoint>> {
    let orthogonal = preserve_right_angles
        && points
            .windows(2)
            .all(|leg| leg[0].x == leg[1].x || leg[0].y == leg[1].y);
    if orthogonal {
        simplify_orthogonal_legs(&mut points);
    }
    let Some(&[start, first]) = points.first_chunk() else {
        return Some(points);
    };
    if start == first {
        return Some(points);
    }
    let &[last, end] = points.last_chunk()?;
    let last_leg = points.len() - 2;
    let leads = orthogonal.then(|| [orthogonal_lead(start, first), orthogonal_lead(end, last)]);
    let lane_normal = |index| {
        let normal = chord_normal(points[index], points[index + 1]);
        let mut amount = offset;
        if let Some([head, tail]) = leads {
            if index == 1 {
                amount = clamp_lead_miter(amount, start, first, head, normal);
            }
            if index + 1 == last_leg {
                amount = clamp_lead_miter(amount, end, last, tail, normal);
            }
        }
        normal.scale(amount)
    };

    let bend_corner = bend_point.as_ref().and_then(|bend| {
        points[1..points.len() - 1]
            .iter()
            .position(|point| *point == **bend)
    });
    if let Some(bend) = bend_point.as_deref_mut()
        && bend_corner.is_none()
        && let Some((leg, _)) = points
            .windows(2)
            .enumerate()
            .filter_map(|(index, leg)| {
                distance_to_segment(*bend, leg[0], leg[1])
                    .ok()
                    .map(|distance| (index, distance))
            })
            .min_by(|(_, left), (_, right)| left.total_cmp(right))
    {
        *bend = add_checked(*bend, lane_normal(leg))?;
    }

    let mut shifted = Vec::with_capacity(points.len() + 4);
    shifted.push(start);
    if let Some([head, _]) = leads {
        push_distinct(&mut shifted, head);
        push_distinct(&mut shifted, add_checked(head, lane_normal(0))?);
    } else if points.len() == 2 {
        let middle = add_checked(
            interpolate_f64(start, end, 0.5),
            chord_normal(start, end).scale(offset),
        )?;
        push_distinct(&mut shifted, middle);
    }
    for (index, corner) in points.windows(3).enumerate() {
        let [before, at, after] = [corner[0], corner[1], corner[2]];
        let incoming = chord_normal(before, at);
        let outgoing = chord_normal(at, after);
        let bisector = (incoming + outgoing).scale(0.5);
        let length_squared = bisector.x * bisector.x + bisector.y * bisector.y;
        let incoming_lane = lane_normal(index);
        let outgoing_lane = lane_normal(index + 1);
        let bend = bend_point
            .as_deref_mut()
            .filter(|_| bend_corner == Some(index));
        if length_squared < 0.0625 {
            let shifted_in = add_checked(at, incoming_lane)?;
            push_distinct(&mut shifted, shifted_in);
            push_distinct(&mut shifted, add_checked(at, outgoing_lane)?);
            if let Some(bend) = bend {
                *bend = shifted_in;
            }
        } else {
            let miter = (incoming_lane + outgoing_lane).scale(0.5 / length_squared);
            let shifted_corner = add_checked(at, miter)?;
            push_distinct(&mut shifted, shifted_corner);
            if let Some(bend) = bend {
                *bend = shifted_corner;
            }
        }
    }
    if let Some([_, tail]) = leads {
        push_distinct(&mut shifted, add_checked(tail, lane_normal(last_leg))?);
        push_distinct(&mut shifted, tail);
    }
    push_distinct(&mut shifted, end);
    Some(shifted)
}

fn simplify_orthogonal_legs(points: &mut Vec<CanvasPoint>) {
    let mut kept = 0;
    for index in 0..points.len() {
        let next = points[index];
        if kept >= 2 {
            let before = points[kept - 2];
            let prev = points[kept - 1];
            let same_vertical_run = before.x == prev.x
                && prev.x == next.x
                && prev.y >= before.y.min(next.y)
                && prev.y <= before.y.max(next.y);
            let same_horizontal_run = before.y == prev.y
                && prev.y == next.y
                && prev.x >= before.x.min(next.x)
                && prev.x <= before.x.max(next.x);
            if same_vertical_run || same_horizontal_run {
                kept -= 1;
            }
        }
        points[kept] = next;
        kept += 1;
    }
    points.truncate(kept);
}

fn orthogonal_lead(anchor: CanvasPoint, next: CanvasPoint) -> CanvasPoint {
    let span = (f64::from(next.x) - f64::from(anchor.x))
        .abs()
        .max((f64::from(next.y) - f64::from(anchor.y)).abs());
    let fraction = (f64::from(EdgeRoute::DEFAULT_ORTHOGONAL_OFFSET) / span).min(0.25);
    interpolate_f64(anchor, next, fraction)
}

fn clamp_lead_miter(
    offset: f32,
    anchor: CanvasPoint,
    corner: CanvasPoint,
    transition: CanvasPoint,
    adjacent_normal: CanvasPoint,
) -> f32 {
    let normal = chord_normal(anchor, corner);
    let outward = normal.y * adjacent_normal.x - normal.x * adjacent_normal.y;
    let available = transition.distance_to(corner);
    if outward > 0.0 {
        offset.max(-available)
    } else if outward < 0.0 {
        offset.min(available)
    } else {
        offset
    }
}

pub(super) fn chord_normal(from: CanvasPoint, to: CanvasPoint) -> CanvasPoint {
    let dx = f64::from(to.x) - f64::from(from.x);
    let dy = f64::from(to.y) - f64::from(from.y);
    let len = dx.hypot(dy);
    if !len.is_finite() || len <= f64::EPSILON {
        return CanvasPoint::new(0.0, -1.0);
    }
    CanvasPoint::new((-dy / len) as f32, (dx / len) as f32)
}
