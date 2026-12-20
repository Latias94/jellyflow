//! Screen-space clipping with distances measured on the original polyline.
use crate::{ViewPoint, ViewRect};

/// Sorted, disjoint visible intervals of a segment outside a union of rectangles.
/// A point contact removes no length. A stationary segment is either fully hidden or visible.
pub fn visible_segment_intervals_outside_rects(
    a: ViewPoint,
    b: ViewPoint,
    knockouts: &[ViewRect],
    out: &mut Vec<(f32, f32)>,
) {
    let mut precise = Vec::new();
    visible_intervals(a, b, knockouts, &mut precise);
    out.clear();
    out.extend(
        precise
            .into_iter()
            .map(|(lo, hi)| (lo as f32, hi as f32))
            .filter(|(lo, hi)| lo < hi),
    );
}

fn visible_intervals(
    a: ViewPoint,
    b: ViewPoint,
    knockouts: &[ViewRect],
    out: &mut Vec<(f64, f64)>,
) {
    out.clear();
    if !a.is_finite() || !b.is_finite() {
        return;
    }
    for &rect in knockouts {
        if !rect.is_positive_finite() {
            continue;
        }
        let mut enter = 0.0_f64;
        let mut exit = 1.0_f64;
        // Liang-Barsky clipping, one pair of parallel planes per axis.
        for (start, end, lo, hi) in [
            (a.x, b.x, rect.origin.x, rect.origin.x + rect.size.width),
            (a.y, b.y, rect.origin.y, rect.origin.y + rect.size.height),
        ] {
            let delta = f64::from(end) - f64::from(start);
            if delta == 0.0 {
                if start < lo || start > hi {
                    exit = 0.0;
                    break;
                }
                continue;
            }
            let t0 = (f64::from(lo) - f64::from(start)) / delta;
            let t1 = (f64::from(hi) - f64::from(start)) / delta;
            enter = enter.max(t0.min(t1));
            exit = exit.min(t0.max(t1));
        }
        if enter < exit {
            out.push((enter, exit));
        }
    }
    out.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    // Write the complement over the processed prefix, reusing the caller's buffer.
    let mut cursor = 0.0_f64;
    let mut count = 0;
    for i in 0..out.len() {
        let (start, end) = out[i];
        if start > cursor {
            out[count] = (cursor, start);
            count += 1;
        }
        cursor = cursor.max(end);
    }
    out.truncate(count);
    if cursor < 1.0 {
        out.push((cursor, 1.0));
    }
}

/// Splits a polyline into continuous strips. Distances retain their original origin,
/// including through gaps. Mismatched, decreasing or non-finite input yields no strips.
#[must_use]
pub fn knockout_polyline_spans(
    points: &[ViewPoint],
    distances: &[f32],
    knockouts: &[ViewRect],
) -> Vec<(Vec<ViewPoint>, Vec<f32>)> {
    let mut spans = Vec::new();
    if points.len() != distances.len()
        || points.iter().any(|p| !p.is_finite())
        || distances.iter().any(|d| !d.is_finite())
        || distances.windows(2).any(|d| d[1] < d[0])
    {
        return spans;
    }
    let mut intervals = Vec::new();
    let mut strip = (Vec::new(), Vec::new());
    for (pair, lengths) in points.windows(2).zip(distances.windows(2)) {
        let (a, b) = (pair[0], pair[1]);
        if a == b {
            if lengths[0] != lengths[1] && !strip.0.is_empty() {
                spans.push(std::mem::take(&mut strip));
            }
            continue;
        }
        visible_intervals(a, b, knockouts, &mut intervals);
        let append = |strip: &mut (Vec<ViewPoint>, Vec<f32>), t: f64| {
            let lerp = |a: f32, b: f32| ((1.0 - t) * f64::from(a) + t * f64::from(b)) as f32;
            strip.0.push(ViewPoint::new(lerp(a.x, b.x), lerp(a.y, b.y)));
            strip.1.push(lerp(lengths[0], lengths[1]));
        };
        if intervals.first().is_none_or(|&(start, _)| start > 0.0) && !strip.0.is_empty() {
            spans.push(std::mem::take(&mut strip));
        }
        for &(start, end) in &intervals {
            if strip.0.is_empty() {
                append(&mut strip, start);
            }
            append(&mut strip, end);
            if end < 1.0 {
                spans.push(std::mem::take(&mut strip));
            }
        }
    }
    if !strip.0.is_empty() {
        spans.push(strip);
    }
    spans
}
