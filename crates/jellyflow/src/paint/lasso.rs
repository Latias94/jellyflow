use crate::{ViewPoint, ViewRect, ViewSize};
pub const MAX_SCANLINES: usize = 1024;

/// Visit clipped, non-overlapping even-odd fill rectangles at row midpoints.
pub fn walk_even_odd_scanlines(
    points: &[ViewPoint],
    clip: ViewRect,
    pixels_per_point: f32,
    crossings: &mut Vec<f32>,
    mut emit: impl FnMut(ViewRect),
) {
    crossings.clear();
    if points.len() < 3
        || !clip.is_positive_finite()
        || !pixels_per_point.is_finite()
        || pixels_per_point <= 0.
    {
        return;
    }
    let (mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in points {
        if !p.is_finite() {
            return;
        }
        top = top.min(p.y);
        bottom = bottom.max(p.y);
    }
    top = top.max(clip.top());
    bottom = bottom.min(clip.bottom());
    if top >= bottom {
        return;
    }
    let rows = ((bottom - top) * pixels_per_point)
        .ceil()
        .clamp(1., MAX_SCANLINES as f32) as usize;
    let y_at = |i: usize| {
        (f64::from(top) + (f64::from(bottom) - f64::from(top)) * i as f64 / rows as f64) as f32
    };
    for row in 0..rows {
        let (a_y, b_y) = (y_at(row), y_at(row + 1));
        if a_y >= b_y {
            continue;
        }
        let y = a_y.midpoint(b_y);
        crossings.clear();
        let mut a = points[points.len() - 1];
        for &b in points {
            if (a.y > y) != (b.y > y) {
                let t = (f64::from(y) - f64::from(a.y)) / (f64::from(b.y) - f64::from(a.y));
                crossings.push(((1. - t) * f64::from(a.x) + t * f64::from(b.x)) as f32);
            }
            a = b;
        }
        crossings.sort_unstable_by(f32::total_cmp);
        for &[left, right] in crossings.as_chunks::<2>().0 {
            let l = left.max(clip.left());
            let r = right.min(clip.right());
            if r > l {
                emit(ViewRect::new(
                    ViewPoint::new(l, a_y),
                    ViewSize::new(r - l, b_y - a_y),
                ));
            }
        }
    }
}
