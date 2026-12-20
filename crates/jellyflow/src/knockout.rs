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
    let mut precise = Vec::new();
    visible_segment_intervals_outside_rects_f64(a, b, knockouts, &mut precise);
    out.clear();
    out.extend(
        precise
            .into_iter()
            .map(|(lo, hi)| (lo as f32, hi as f32))
            .filter(|(lo, hi)| lo < hi),
    );
}

/// Like [`visible_segment_intervals_outside_rects`], retaining subpixel gaps
/// even when the segment extends millions of pixels beyond the viewport.
pub fn visible_segment_intervals_outside_rects_f64(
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
        if let Some(interval) = clip_segment_to_rect_f64(a, b, rect) {
            out.push(interval);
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
    if points.len() != distances.len()
        || points.iter().any(|p| !p.is_finite())
        || distances.iter().any(|d| !d.is_finite())
        || distances.windows(2).any(|d| d[1] < d[0])
    {
        return spans;
    }
    let mut intervals = Vec::new();
    let mut strip = Vec::new();
    for (pair, lengths) in points.windows(2).zip(distances.windows(2)) {
        let (a, b) = (pair[0], pair[1]);
        if a == b {
            if lengths[0] != lengths[1] && !strip.is_empty() {
                spans.push(std::mem::take(&mut strip));
            }
            continue;
        }
        visible_segment_intervals_outside_rects_f64(a, b, knockouts, &mut intervals);
        let append = |strip: &mut Vec<crate::StrokeSample>, t: f64| {
            let lerp = |a: f32, b: f32| ((1.0 - t) * f64::from(a) + t * f64::from(b)) as f32;
            strip.push(crate::StrokeSample {
                point: ViewPoint::new(lerp(a.x, b.x), lerp(a.y, b.y)),
                distance_px: (1.0 - t) * lengths[0] + t * lengths[1],
            });
        };
        if intervals.first().is_none_or(|&(start, _)| start > 0.0) && !strip.is_empty() {
            spans.push(std::mem::take(&mut strip));
        }
        for &(start, end) in &intervals {
            if strip.is_empty() {
                append(&mut strip, start);
            }
            append(&mut strip, end);
            if end < 1.0 {
                spans.push(std::mem::take(&mut strip));
            }
        }
    }
    if !strip.is_empty() {
        spans.push(strip);
    }
    spans
}
