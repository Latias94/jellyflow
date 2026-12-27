use super::{STROKE_TOLERANCE_PX, Segment, StrokeCap, StrokeSample, visit_intervals};
use crate::{
    EdgeFlattenOptions, EdgePathSegment, PathCommand, ViewPoint, ViewRect, ViewportTransform,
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
    /// Explicit moves after the first, as (screen segment index, arc distance).
    /// A fork may move to exactly the previous endpoint.
    pub subpath_starts: Vec<(usize, f64)>,
}

/// Geometry options for [`prepare_edge_stroke_into`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EdgeStrokePrepareOptions {
    pub simplified_lod: bool,
    pub width_px: f32,
    pub end_width_px: f32,
    pub cap: StrokeCap,
    pub halo_extra_width_px: f32,
    pub label_knockout_px: Option<f32>,
    pub marker_scale: f32,
    pub source_marker: crate::EdgeMarkerKind,
    pub target_marker: crate::EdgeMarkerKind,
    pub source_backoff_px: f32,
    pub target_backoff_px: f32,
    pub target_marker_backoff_px: f32,
}

impl Default for EdgeStrokePrepareOptions {
    fn default() -> Self {
        Self::new(2.0)
    }
}

impl EdgeStrokePrepareOptions {
    #[must_use]
    pub const fn new(width_px: f32) -> Self {
        Self {
            simplified_lod: false,
            width_px,
            end_width_px: width_px,
            cap: StrokeCap::Round,
            halo_extra_width_px: 0.0,
            label_knockout_px: None,
            marker_scale: 1.0,
            source_marker: crate::EdgeMarkerKind::None,
            target_marker: crate::EdgeMarkerKind::None,
            source_backoff_px: 0.0,
            target_backoff_px: 0.0,
            target_marker_backoff_px: 0.0,
        }
    }

    #[must_use]
    pub const fn with_simplified_lod(mut self, simplified_lod: bool) -> Self {
        self.simplified_lod = simplified_lod;
        self
    }

    fn tolerance_px(&self) -> f32 {
        if self.simplified_lod {
            2.0
        } else {
            STROKE_TOLERANCE_PX
        }
    }

    #[must_use]
    pub const fn with_end_width_px(mut self, end_width_px: f32) -> Self {
        self.end_width_px = end_width_px;
        self
    }

    #[must_use]
    pub const fn with_cap(mut self, cap: StrokeCap) -> Self {
        self.cap = cap;
        self
    }

    #[must_use]
    pub const fn with_halo_extra_width_px(mut self, halo_extra_width_px: f32) -> Self {
        self.halo_extra_width_px = halo_extra_width_px;
        self
    }

    #[must_use]
    pub const fn with_label_knockout_px(mut self, label_knockout_px: Option<f32>) -> Self {
        self.label_knockout_px = label_knockout_px;
        self
    }

    #[must_use]
    pub const fn with_marker_scale(mut self, marker_scale: f32) -> Self {
        self.marker_scale = marker_scale;
        self
    }

    #[must_use]
    pub const fn with_markers(
        mut self,
        source_marker: crate::EdgeMarkerKind,
        target_marker: crate::EdgeMarkerKind,
    ) -> Self {
        self.source_marker = source_marker;
        self.target_marker = target_marker;
        self
    }

    #[must_use]
    pub const fn with_endpoint_backoff(
        mut self,
        source_backoff_px: f32,
        target_backoff_px: f32,
    ) -> Self {
        self.source_backoff_px = source_backoff_px;
        self.target_backoff_px = target_backoff_px;
        self
    }

    #[must_use]
    pub const fn with_target_marker_backoff_px(mut self, target_marker_backoff_px: f32) -> Self {
        self.target_marker_backoff_px = target_marker_backoff_px;
        self
    }
}

/// Prepared screen-space stroke interval and endpoint marker poses returned by
/// [`prepare_edge_stroke_into`]. Flattened segments, crossing gaps, and expanded label knockouts
/// live in the caller's [`StrokeWalkScratch`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PreparedEdgeStroke {
    pub total_length_px: f64,
    pub interval: super::EdgeStrokeInterval,
    pub marker_poses: [Option<crate::MarkerPose>; 2],
}

fn finalize_prepared_edge_stroke(
    commands: &[PathCommand],
    viewport: ViewportTransform,
    total_length_px: f64,
    crossing_gaps: &[crate::EdgeCrossingGap],
    label_rects: &[ViewRect],
    options: EdgeStrokePrepareOptions,
    scratch: &mut StrokeWalkScratch,
) -> Option<PreparedEdgeStroke> {
    let Some(interval) = super::resolve_edge_stroke_interval_with_cap(
        total_length_px,
        f64::from(options.source_backoff_px),
        f64::from(options.target_backoff_px),
        viewport.zoom,
        options.marker_scale,
        options.source_marker,
        options.target_marker,
        options.width_px,
        options.end_width_px,
        options.cap,
        options.target_marker_backoff_px,
    ) else {
        scratch.screen_segments.clear();
        scratch.flatten_segments.clear();
        scratch.subpath_starts.clear();
        scratch.gaps.clear();
        scratch.knockouts.clear();
        return None;
    };
    super::resolve_path_crossing_gaps_into(
        &scratch.subpath_starts,
        total_length_px,
        crossing_gaps,
        &mut scratch.gaps,
    );
    if let Some(pad) = options
        .label_knockout_px
        .filter(|p| p.is_finite() && *p >= 0.0)
        && !label_rects.is_empty()
    {
        let margin = super::knockout_margin_px(
            pad,
            options.width_px.max(options.end_width_px) * 0.5,
            super::halo_total_extra_width_px(options.halo_extra_width_px),
            options.cap,
        );
        super::expand_knockout_rects_into(label_rects, margin, &mut scratch.knockouts);
    }
    let marker_poses =
        if !interval.source_metrics.is_visible() && !interval.target_metrics.is_visible() {
            [None, None]
        } else {
            let target_marker_backoff = if options.target_marker == crate::EdgeMarkerKind::None {
                0.0
            } else {
                options.target_marker_backoff_px.max(0.0)
            };
            crate::resolve_edge_marker_poses(
                commands,
                &scratch.screen_segments,
                &interval,
                None,
                viewport.zoom,
                (
                    options.source_backoff_px.max(0.0),
                    options.target_backoff_px.max(0.0) + target_marker_backoff,
                ),
            )
        };
    Some(PreparedEdgeStroke {
        total_length_px,
        interval,
        marker_poses,
    })
}

/// Flattens `commands` into screen space, resolves crossing arc gaps, expands label knockouts,
/// solves the trimmed stroke interval, and computes endpoint marker poses inside `scratch`.
///
/// Rejects non-finite endpoint backoffs, invalid viewports, or degenerate paths, clearing
/// `scratch` outputs before returning `None`.
#[must_use]
pub fn prepare_edge_stroke_into(
    commands: &[PathCommand],
    viewport: ViewportTransform,
    crossing_gaps: &[crate::EdgeCrossingGap],
    label_rects: &[ViewRect],
    options: EdgeStrokePrepareOptions,
    scratch: &mut StrokeWalkScratch,
) -> Option<PreparedEdgeStroke> {
    scratch.screen_segments.clear();
    scratch.flatten_segments.clear();
    scratch.subpath_starts.clear();
    scratch.gaps.clear();
    scratch.knockouts.clear();
    if !options.source_backoff_px.is_finite() || !options.target_backoff_px.is_finite() {
        return None;
    }
    let total_length_px =
        flatten_edge_path_to_screen_into(commands, viewport, options.tolerance_px(), scratch)?;
    finalize_prepared_edge_stroke(
        commands,
        viewport,
        total_length_px,
        crossing_gaps,
        label_rects,
        options,
        scratch,
    )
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
        subpath_starts,
        ..
    } = scratch;
    screen_segments.clear();
    flatten_segments.clear();
    subpath_starts.clear();
    if !tol_px.is_finite() || tol_px <= 0.0 || !viewport.pan.is_finite() {
        return None;
    }
    let options = EdgeFlattenOptions::new(tol_px).for_zoom(viewport.zoom)?;
    let projected = crate::routing::flatten_into(
        commands,
        options,
        flatten_segments,
        None,
        Some(subpath_starts),
    )
    .ok()
    .and_then(|_| project_segments(flatten_segments, viewport, screen_segments, subpath_starts));
    if projected.is_none() {
        flatten_segments.clear();
        subpath_starts.clear();
    }
    projected
}

fn project_segments(
    segments: &[EdgePathSegment],
    viewport: ViewportTransform,
    screen_segments: &mut Vec<Segment>,
    moves: &mut Vec<(usize, f64)>,
) -> Option<f64> {
    let mut total = 0.;
    let mut next_move = 0;
    let explicit_moves = !moves.is_empty();
    for (index, s) in segments.iter().enumerate() {
        while explicit_moves && moves.get(next_move).is_some_and(|m| m.0 == index) {
            moves[next_move] = (screen_segments.len(), total);
            next_move += 1;
        }

        let (Some(a), Some(b)) = (
            viewport.screen_point_for_canvas(s.from),
            viewport.screen_point_for_canvas(s.to),
        ) else {
            screen_segments.clear();
            return None;
        };
        let len = (f64::from(a.x) - f64::from(b.x)).hypot(f64::from(a.y) - f64::from(b.y));
        if len > 0. {
            if !explicit_moves && screen_segments.last().is_some_and(|last| last.1 != a) {
                moves.push((screen_segments.len(), total));
            }
            screen_segments.push((a, b, len));
            total += len;
        }
    }
    if explicit_moves {
        moves.truncate(next_move);
        moves.retain(|m| m.0 > 0 && m.0 < screen_segments.len());
        moves.dedup_by_key(|m| m.0);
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
        scratch.subpath_starts.clear();
        scratch.gaps.clear();
        let segments = self.edge_plan.paint_span(item)?;
        let total = project_segments(
            segments,
            self.viewport,
            &mut scratch.screen_segments,
            &mut scratch.subpath_starts,
        )?;
        crate::resolve_path_crossing_gaps_into(
            &scratch.subpath_starts,
            total,
            self.edge_plan.crossing_gaps(item),
            &mut scratch.gaps,
        );
        Some(total)
    }

    /// Projects the already-refined paint polyline (falling back to flattening `commands`
    /// only when no paint span is cached), resolves crossing arc gaps, computes the trimmed
    /// stroke interval, expands label knockouts, and solves endpoint marker poses into `scratch`
    /// with zero steady-state allocations.
    #[must_use]
    pub fn prepare_edge_stroke_into(
        &self,
        item: &crate::EdgePaintItem,
        view: &crate::CanvasView,
        label_rects: &[ViewRect],
        options: EdgeStrokePrepareOptions,
        scratch: &mut StrokeWalkScratch,
    ) -> Option<PreparedEdgeStroke> {
        scratch.screen_segments.clear();
        scratch.flatten_segments.clear();
        scratch.subpath_starts.clear();
        scratch.gaps.clear();
        scratch.knockouts.clear();
        if !options.source_backoff_px.is_finite() || !options.target_backoff_px.is_finite() {
            return None;
        }
        let commands = self
            .edge_plan
            .path(item, view)
            .map_or(&[][..], |p| p.commands);
        let total_length_px =
            if let Some(segments) = self.edge_plan.paint_span(item).filter(|s| !s.is_empty()) {
                project_segments(
                    segments,
                    self.viewport,
                    &mut scratch.screen_segments,
                    &mut scratch.subpath_starts,
                )?
            } else if !commands.is_empty() {
                flatten_edge_path_to_screen_into(
                    commands,
                    self.viewport,
                    options.tolerance_px(),
                    scratch,
                )?
            } else {
                return None;
            };
        finalize_prepared_edge_stroke(
            commands,
            self.viewport,
            total_length_px,
            self.edge_plan.crossing_gaps(item),
            label_rects,
            options,
            scratch,
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CanvasPoint, EdgeCrossingGap, EdgeMarkerKind, ViewSize};

    #[test]
    fn prepare_edge_stroke_into_populates_scratch_and_rejects_invalid_inputs() {
        let commands = [
            PathCommand::MoveTo(CanvasPoint::new(0.0, 0.0)),
            PathCommand::CubicTo {
                control1: CanvasPoint::new(40.0, 120.0),
                control2: CanvasPoint::new(160.0, -120.0),
                to: CanvasPoint::new(200.0, 0.0),
            },
        ];
        let viewport = ViewportTransform::default();
        let gaps = [EdgeCrossingGap::new(CanvasPoint::new(100., 0.), 0.5, 10.)];
        let labels = [ViewRect::new(
            ViewPoint::new(80.0, -10.0),
            ViewSize::new(40.0, 20.0),
        )];
        let options = EdgeStrokePrepareOptions::new(3.0)
            .with_end_width_px(1.5)
            .with_halo_extra_width_px(5.5)
            .with_label_knockout_px(Some(4.0))
            .with_markers(EdgeMarkerKind::Bar, EdgeMarkerKind::Arrow)
            .with_endpoint_backoff(2.0, 4.0)
            .with_target_marker_backoff_px(3.0);

        let mut scratch = StrokeWalkScratch::default();
        let prepared =
            prepare_edge_stroke_into(&commands, viewport, &gaps, &labels, options, &mut scratch)
                .expect("valid edge stroke preparation");
        assert!(prepared.total_length_px > 200.0);
        assert!(!scratch.screen_segments.is_empty());
        assert_eq!(scratch.gaps.len(), 1);
        assert_eq!(scratch.knockouts.len(), 1);
        assert!(prepared.marker_poses[0].is_some());
        assert!(prepared.marker_poses[1].is_some());

        // Simplified LOD relaxes flatten tolerance, producing fewer or equal segments.
        let fine_len = scratch.screen_segments.len();
        let coarse = prepare_edge_stroke_into(
            &commands,
            viewport,
            &gaps,
            &labels,
            options.with_simplified_lod(true),
            &mut scratch,
        )
        .expect("simplified LOD preparation");
        assert!(coarse.total_length_px > 200.0);
        assert!(scratch.screen_segments.len() <= fine_len);

        // Non-finite endpoint backoff returns None and leaves scratch outputs empty.
        let bad = prepare_edge_stroke_into(
            &commands,
            viewport,
            &gaps,
            &labels,
            options.with_endpoint_backoff(f32::NAN, 0.0),
            &mut scratch,
        );
        assert!(bad.is_none());
        assert!(scratch.screen_segments.is_empty());
        assert!(scratch.flatten_segments.is_empty());
        assert!(scratch.gaps.is_empty());
        assert!(scratch.knockouts.is_empty());
    }

    #[test]
    fn frame_plan_prepare_edge_stroke_into_reuses_paint_span_and_rejects_stale_items() {
        let mut graph: crate::Graph = crate::Graph::new();
        let a = graph.add_node(
            crate::Node::new("A", CanvasPoint::new(40.0, 120.0), ())
                .with_fixed_size(crate::CanvasSize::new(100.0, 60.0)),
        );
        let b = graph.add_node(
            crate::Node::new("B", CanvasPoint::new(360.0, 120.0), ())
                .with_fixed_size(crate::CanvasSize::new(100.0, 60.0)),
        );
        let c = graph.add_node(
            crate::Node::new("C", CanvasPoint::new(200.0, 20.0), ())
                .with_fixed_size(crate::CanvasSize::new(100.0, 60.0)),
        );
        let d = graph.add_node(
            crate::Node::new("D", CanvasPoint::new(200.0, 220.0), ())
                .with_fixed_size(crate::CanvasSize::new(100.0, 60.0)),
        );
        graph.add_edge(crate::Edge::between_nodes(a, b));
        graph.add_edge(crate::Edge::between_nodes(c, d));
        let store = crate::GraphStore::new(graph);
        let mut profile = crate::CanvasProfile::default();
        profile.scene.edge_crossings = crate::EdgeCrossingPolicy::Gap {
            width_px: 12.0,
            max_crossings: 8,
        };
        let mut engine = crate::CanvasEngine::new(profile);
        let viewport = ViewSize::new(800.0, 500.0);
        let mount = engine.begin_frame(&store, viewport);
        let frame = engine.finish_frame(&store, mount, []);

        let lower = frame
            .edge_plan
            .resting_edges
            .iter()
            .find(|item| !frame.edge_plan.crossing_gaps(item).is_empty())
            .copied()
            .expect("crossing edge item");
        let labels = [ViewRect::new(
            ViewPoint::new(220.0, 138.0),
            ViewSize::new(44.0, 20.0),
        )];
        let options = EdgeStrokePrepareOptions::new(2.5)
            .with_label_knockout_px(Some(3.0))
            .with_markers(EdgeMarkerKind::Bar, EdgeMarkerKind::ArrowClosed);

        let mut scratch = StrokeWalkScratch::default();
        let prepared = frame
            .prepare_edge_stroke_into(&lower, engine.view(), &labels, options, &mut scratch)
            .expect("frame-plan prepared edge stroke");
        assert!(prepared.total_length_px > 100.0);
        assert!(!scratch.screen_segments.is_empty());
        assert!(
            scratch.flatten_segments.is_empty(),
            "cached paint_span must avoid re-flattening commands"
        );
        assert_eq!(scratch.gaps.len(), 1);
        assert_eq!(scratch.knockouts.len(), 1);
        assert!(prepared.marker_poses[0].is_some());
        assert!(prepared.marker_poses[1].is_some());

        // Non-finite backoff clears scratch and returns None.
        assert!(
            frame
                .prepare_edge_stroke_into(
                    &lower,
                    engine.view(),
                    &labels,
                    options.with_endpoint_backoff(f32::INFINITY, 0.0),
                    &mut scratch,
                )
                .is_none()
        );
        assert!(scratch.screen_segments.is_empty());
        assert!(scratch.gaps.is_empty());
        assert!(scratch.knockouts.is_empty());

        // Stale item from an older generation clears scratch and returns None.
        let mut stale = lower;
        stale.generation = stale.generation.wrapping_add(1);
        assert!(
            frame
                .prepare_edge_stroke_into(&stale, engine.view(), &labels, options, &mut scratch)
                .is_none()
        );
        assert!(scratch.screen_segments.is_empty());
        assert!(scratch.gaps.is_empty());
        assert!(scratch.knockouts.is_empty());
    }
}
