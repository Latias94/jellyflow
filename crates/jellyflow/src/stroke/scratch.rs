use super::{Segment, StrokeCap, StrokeSample, visit_intervals};
use crate::{
    EdgeFlattenOptions, EdgePathSegment, PathCommand, ViewPoint, ViewRect, ViewportTransform,
    flatten_commands_into,
};
use std::ops::Range;

/// Independent fields allow one edge to be projected, clipped and painted without copying.
#[derive(Debug, Default, Clone)]
pub struct StrokeWalkScratch {
    pub screen_segments: Vec<(ViewPoint, ViewPoint, f64)>,
    pub knockouts: Vec<ViewRect>,
    pub gaps: Vec<Range<f64>>,
    pub intervals: Vec<(f64, f64)>,
    pub run: Vec<StrokeSample>,
    pub flatten_segments: Vec<EdgePathSegment>,
}

/// Replace both segment buffers. Empty paths have zero length, invalid paths return None.
pub fn flatten_edge_path_to_screen_into(
    commands: &[PathCommand],
    viewport: ViewportTransform,
    tol_px: f32,
    scratch: &mut StrokeWalkScratch,
) -> Option<f64> {
    let StrokeWalkScratch {
        screen_segments,
        flatten_segments,
        ..
    } = scratch;
    screen_segments.clear();
    flatten_segments.clear();
    if !tol_px.is_finite() || tol_px <= 0.0 || !viewport.pan.is_finite() {
        return None;
    }
    let options = EdgeFlattenOptions::new(tol_px).for_zoom(viewport.zoom)?;
    flatten_commands_into(commands, options, flatten_segments).ok()?;
    project_segments(flatten_segments, viewport, screen_segments).or_else(|| {
        flatten_segments.clear();
        None
    })
}

fn project_segments(
    segments: &[EdgePathSegment],
    viewport: ViewportTransform,
    screen_segments: &mut Vec<Segment>,
) -> Option<f64> {
    let mut total = 0.;
    for s in segments {
        let (Some(a), Some(b)) = (
            viewport.screen_point_for_canvas(s.from),
            viewport.screen_point_for_canvas(s.to),
        ) else {
            screen_segments.clear();
            return None;
        };
        let len = (f64::from(a.x) - f64::from(b.x)).hypot(f64::from(a.y) - f64::from(b.y));
        if len > 0. {
            screen_segments.push((a, b, len));
            total += len;
        }
    }
    Some(total)
}

impl crate::FramePlan {
    /// Project the already refined paint polyline and resolve crossing cuts in original
    /// arc coordinates. A stale item clears both outputs. No second subdivision is needed.
    pub fn project_edge_stroke_into(
        &self,
        item: &crate::EdgePaintItem,
        scratch: &mut StrokeWalkScratch,
    ) -> Option<f64> {
        scratch.screen_segments.clear();
        scratch.flatten_segments.clear();
        scratch.gaps.clear();
        let segments = self.edge_plan.paint_span(item)?;
        let total = project_segments(segments, self.viewport, &mut scratch.screen_segments)?;
        crate::resolve_crossing_arc_gaps_into(
            total,
            self.edge_plan.crossing_gaps(item),
            &mut scratch.gaps,
        );
        Some(total)
    }
}

/// Test undashed visible ink, including trims, knockouts and sorted disjoint gaps.
pub fn segments_intersect_rect_with_gaps_scratch(
    segments: &[Segment],
    extent: Range<f64>,
    clip: ViewRect,
    knockouts: &[ViewRect],
    gaps: &[Range<f64>],
    intervals: &mut Vec<(f64, f64)>,
) -> bool {
    visit_intervals(
        segments,
        extent,
        clip,
        knockouts,
        gaps,
        intervals,
        |_, _, _| true,
    )
}

/// Visit solid shaft ranges remaining after sorted crossing gaps. All distances are absolute.
pub fn for_each_shaft_segment(
    shaft: Range<f64>,
    gaps: &[Range<f64>],
    mut emit: impl FnMut(Range<f64>),
) {
    let mut start = shaft.start;
    if shaft.is_empty() {
        return;
    }
    for gap in gaps {
        if gap.start >= shaft.end {
            break;
        }
        if gap.is_empty() || gap.end <= start {
            continue;
        }
        if start < gap.start {
            emit(start..gap.start);
        }
        start = gap.end;
        if start >= shaft.end {
            return;
        }
    }
    emit(start..shaft.end);
}

/// Select caps separately at the two ends of a run, including dashed runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrokeCapPolicy {
    pub endpoint_cap: StrokeCap,
    pub crossing_cut_cap: StrokeCap,
}
impl Default for StrokeCapPolicy {
    fn default() -> Self {
        Self {
            endpoint_cap: StrokeCap::default(),
            crossing_cut_cap: StrokeCap::Butt,
        }
    }
}
impl StrokeCapPolicy {
    /// Only interior cuts replace the configured cap. Gaps must be sorted and merged.
    pub fn caps(self, run: Range<f64>, shaft: Range<f64>, gaps: &[Range<f64>]) -> [StrokeCap; 2] {
        let at = |d: f64, start: bool| {
            let near = |x: f64| (x - d).abs() <= 4. * f64::EPSILON * d.abs().max(1.);
            if d > shaft.start
                && d < shaft.end
                && gaps
                    .iter()
                    .any(|g| near(if start { g.end } else { g.start }))
            {
                self.crossing_cut_cap
            } else {
                self.endpoint_cap
            }
        };
        [at(run.start, true), at(run.end, false)]
    }
}
