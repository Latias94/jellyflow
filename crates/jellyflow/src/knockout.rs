//! Screen-space clipping with distances measured on the original polyline.
use crate::stroke::clip_segment_to_rect_f64;
use crate::{ViewPoint, ViewRect};

/// Sorted, disjoint visible intervals of a segment outside a union of rectangles.
/// A point contact removes no length. A stationary segment is either fully hidden or visible.
pub fn visible_segment_intervals_outside_rects(
    a: ViewPoint,
    b: ViewPoint,
    knockouts: &[ViewRect],
    out: &mut Vec<(f32, f32)>,
) {
    visible_intervals(a, b, knockouts, out, |x| x as f32);
}

/// Like [`visible_segment_intervals_outside_rects`], retaining subpixel gaps
/// even when the segment extends millions of pixels beyond the viewport.
pub fn visible_segment_intervals_outside_rects_f64(
    a: ViewPoint,
    b: ViewPoint,
    knockouts: &[ViewRect],
    out: &mut Vec<(f64, f64)>,
) {
    visible_intervals(a, b, knockouts, out, |x| x);
}

fn visible_intervals<T: PartialOrd + Copy>(
    a: ViewPoint,
    b: ViewPoint,
    knockouts: &[ViewRect],
    out: &mut Vec<(T, T)>,
    cast: impl Fn(f64) -> T,
) {
    out.clear();
    if !a.is_finite() || !b.is_finite() {
        return;
    }
    for &rect in knockouts {
        if let Some((lo, hi)) = clip_segment_to_rect_f64(a, b, rect)
            && lo < hi
        {
            out.push((cast(lo), cast(hi)));
        }
    }
    out.sort_unstable_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    // Write the complement over the processed prefix, reusing the caller's buffer.
    let mut cursor = cast(0.0);
    let mut count = 0;
    for i in 0..out.len() {
        let (start, end) = out[i];
        if start > cursor {
            out[count] = (cursor, start);
            count += 1;
        }
        if end > cursor {
            cursor = end;
        }
    }
    out.truncate(count);
    if cursor < cast(1.0) {
        out.push((cursor, cast(1.0)));
    }
}

/// Lossy compatibility wrapper for [knockout_polyline_spans_f64].
/// Splits a polyline into continuous strips. Distances retain their original origin,
/// including through gaps. Mismatched, decreasing or non-finite input yields no strips.
#[must_use]
pub fn knockout_polyline_spans(
    points: &[ViewPoint],
    distances: &[f32],
    knockouts: &[ViewRect],
) -> Vec<(Vec<ViewPoint>, Vec<f32>)> {
    let precise: Vec<_> = distances.iter().copied().map(f64::from).collect();
    knockout_polyline_spans_f64(points, &precise, knockouts)
        .into_iter()
        .map(|strip| {
            strip
                .into_iter()
                .map(|s| (s.point, s.distance_px as f32))
                .unzip()
        })
        .collect()
}

/// Split a polyline while retaining absolute double-precision arc lengths.
#[must_use]
pub fn knockout_polyline_spans_f64(
    points: &[ViewPoint],
    distances: &[f64],
    knockouts: &[ViewRect],
) -> Vec<Vec<crate::StrokeSample>> {
    let mut spans = Vec::new();
    walk_knockout_polyline_spans_with_scratch(
        points,
        distances,
        knockouts,
        &mut Vec::new(),
        &mut Vec::new(),
        |strip| spans.push(strip.to_vec()),
    );
    spans
}

/// Visit each continuous strip with absolute distances. Both buffers retain capacity.
pub fn walk_knockout_polyline_spans_with_scratch(
    points: &[ViewPoint],
    distances: &[f64],
    knockouts: &[ViewRect],
    intervals: &mut Vec<(f64, f64)>,
    strip: &mut Vec<crate::StrokeSample>,
    mut emit: impl FnMut(&[crate::StrokeSample]),
) {
    intervals.clear();
    strip.clear();
    if points.len() != distances.len()
        || points.iter().any(|p| !p.is_finite())
        || distances.iter().any(|d| !d.is_finite())
        || distances.windows(2).any(|d| d[1] < d[0])
    {
        return;
    }

    for (pair, lengths) in points.windows(2).zip(distances.windows(2)) {
        let (a, b) = (pair[0], pair[1]);
        if a == b {
            if lengths[0] != lengths[1] && !strip.is_empty() {
                emit(strip);
                strip.clear();
            }
            continue;
        }
        visible_segment_intervals_outside_rects_f64(a, b, knockouts, intervals);
        let append = |strip: &mut Vec<crate::StrokeSample>, t: f64| {
            let lerp = |a: f32, b: f32| ((1.0 - t) * f64::from(a) + t * f64::from(b)) as f32;
            strip.push(crate::StrokeSample {
                point: ViewPoint::new(lerp(a.x, b.x), lerp(a.y, b.y)),
                distance_px: (1.0 - t) * lengths[0] + t * lengths[1],
            });
        };
        if intervals.first().is_none_or(|&(start, _)| start > 0.0) && !strip.is_empty() {
            emit(strip);
            strip.clear();
        }
        for &(start, end) in intervals.iter() {
            if strip.is_empty() {
                append(strip, start);
            }
            append(strip, end);
            if end < 1.0 {
                emit(strip);
                strip.clear();
            }
        }
    }
    if !strip.is_empty() {
        emit(strip);
    }
}
