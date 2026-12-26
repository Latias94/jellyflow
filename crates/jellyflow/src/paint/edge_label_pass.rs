//! Two-phase label layout. Hosts measure and render using stable frame slot indices.
use super::CanvasChromeStyle;
use crate::{
    EdgeId, EdgeLabelCandidate, FrameHits, FramePlan, FxHashMap, GraphSource, LabelLayoutScratch,
    ViewPoint, ViewRect, ViewSize,
};
use std::ops::Range;

/// Report actual pane-local native geometry after clipping. Missing feedback suppresses a slot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum EdgeLabelFeedback {
    #[default]
    Suppressed,
    Visible {
        visual: ViewRect,
        hit: ViewRect,
    },
}

#[derive(Default, Debug)]
pub struct EdgeLabelPassScratch {
    layout: LabelLayoutScratch,
    bends: FxHashMap<EdgeId, (ViewPoint, f32)>,
    obstacles: Vec<ViewRect>,
    knockouts: Vec<ViewRect>,
    ranges: FxHashMap<EdgeId, Range<usize>>,
}
impl EdgeLabelPassScratch {
    /// Visible native rectangles in label slot order. Valid until the next prepare or finalize.
    pub fn knockouts_for_edge(&self, edge: EdgeId) -> &[ViewRect] {
        self.ranges
            .get(&edge)
            .map_or(&[], |r| &self.knockouts[r.clone()])
    }
}

/// Reuse one pass and scratch per pane. Candidate indices match `FramePlan::edge_labels`.
#[derive(Default, Debug)]
pub struct EdgeLabelPass {
    slots: Vec<(EdgeId, usize)>,
    candidates: Vec<EdgeLabelCandidate>,
    resolved: Vec<Option<ViewRect>>,
    feedback: Vec<EdgeLabelFeedback>,
    target: Option<(EdgeId, usize)>,
    pub attach_label_rect: Option<ViewRect>,
}
impl EdgeLabelPass {
    /// Each candidate starts unmeasured. Set its size before resolving the layout.
    pub fn prepare_candidates<S: GraphSource + ?Sized>(
        &mut self,
        frame: &FramePlan,
        source: &S,
        chrome: &CanvasChromeStyle,
        scratch: &mut EdgeLabelPassScratch,
    ) -> &mut [EdgeLabelCandidate] {
        self.prepare_candidates_with_attach(frame, source, chrome, scratch)
            .1
    }

    /// Prepares unmeasured candidates for `frame` and returns both the resolved drag-attach
    /// `(edge, label_index)` target and the mutable candidate slice so hosts can measure and
    /// style the attach target in a single pass.
    pub fn prepare_candidates_with_attach<S: GraphSource + ?Sized>(
        &mut self,
        frame: &FramePlan,
        source: &S,
        chrome: &CanvasChromeStyle,
        scratch: &mut EdgeLabelPassScratch,
    ) -> (Option<(EdgeId, usize)>, &mut [EdgeLabelCandidate]) {
        self.attach_label_rect = None;
        let candidate_target = frame
            .presentation
            .edge_attach_target()
            .and_then(|(edge, slot)| {
                let slot = slot?;
                let view_edge = crate::ViewEdgeId::Authored(edge);
                (!frame.presentation.is_edge_marked_for_cut(view_edge)
                    && !frame.presentation.is_edge_splice_target(view_edge))
                .then_some((edge, slot))
            });
        self.target = None;
        self.slots.clear();
        self.candidates.clear();
        self.resolved.clear();
        self.feedback.clear();
        scratch.ranges.clear();
        scratch.knockouts.clear();
        scratch.bends.clear();
        let clearance = (chrome.bend_handle_radius + 6.).max(frame.handle_radius() + 1.);
        scratch.bends.extend(
            frame
                .bend_handles()
                .iter()
                .map(|h| (h.edge, (h.screen_pos, clearance))),
        );
        for item in frame.edge_labels() {
            let slot = (item.edge, item.label_index);
            if candidate_target == Some(slot) {
                self.target = Some(slot);
            }
            self.slots.push(slot);
            let pinned = frame
                .presentation
                .dragging_edge_label
                .is_some_and(|d| d.edge == item.edge && d.label_index == item.label_index)
                || source.edge(item.edge).is_some_and(|edge| {
                    !edge
                        .label_at(item.label_index)
                        .map_or(edge.label_placement, |(_, p)| p)
                        .is_auto()
                });
            self.candidates.push(
                EdgeLabelCandidate::new(item.screen_pos, ViewSize::default())
                    .with_bend_handle(scratch.bends.get(&item.edge).copied())
                    .with_pinned(pinned),
            );
        }
        (self.target, &mut self.candidates)
    }

    /// Returns the mutable slice of prepared candidates in `FramePlan::edge_labels` order.
    pub fn candidates_mut(&mut self) -> &mut [EdgeLabelCandidate] {
        &mut self.candidates
    }
    /// Place pinned labels first and clear any previous native feedback.
    pub fn resolve_layout(
        &mut self,
        frame: &FramePlan,
        scratch: &mut EdgeLabelPassScratch,
    ) -> &[Option<ViewRect>] {
        self.resolve_layout_with_hits(frame, &frame.hit_plan.hits, scratch)
    }
    /// Account for native headers measured earlier in the current frame.
    pub fn resolve_layout_with_hits(
        &mut self,
        frame: &FramePlan,
        hits: &FrameHits,
        scratch: &mut EdgeLabelPassScratch,
    ) -> &[Option<ViewRect>] {
        scratch.obstacles.clear();
        scratch
            .obstacles
            .extend(frame.label_obstacles_with_hits(hits));
        scratch.layout.resolve_into(
            frame.effective_safe_view_rect().unwrap_or_default(),
            &self.candidates,
            &scratch.obstacles,
            &mut self.resolved,
        );
        self.feedback.clear();
        self.feedback
            .resize(self.slots.len(), EdgeLabelFeedback::Suppressed);
        &self.resolved
    }
    pub fn rect(&self, index: usize) -> Option<ViewRect> {
        self.resolved.get(index).copied().flatten()
    }
    /// Returns the active drag-attach `(edge, label_index)` target resolved for this pass, if any.
    #[must_use]
    pub const fn attach_target(&self) -> Option<(EdgeId, usize)> {
        self.target
    }
    /// Reports whether the candidate at `index` is the active drag-attach label target.
    #[must_use]
    pub fn is_attach_target(&self, index: usize) -> bool {
        self.target.is_some() && self.slots.get(index).copied() == self.target
    }
    /// Returns the measured visual rectangle of the active drag-attach label slot after
    /// [`Self::finalize`], if visible.
    #[must_use]
    pub const fn attach_label_rect(&self) -> Option<ViewRect> {
        self.attach_label_rect
    }
    /// Use the candidate index, independent of the label index within its edge.
    /// Omitted, invalid or unplaced rectangles cannot become hit targets.
    pub fn report_feedback(&mut self, index: usize, feedback: EdgeLabelFeedback) {
        if self.rect(index).is_some() {
            self.feedback[index] = match feedback {
                EdgeLabelFeedback::Visible { visual, hit }
                    if visual.is_positive_finite() && hit.is_positive_finite() =>
                {
                    feedback
                }
                _ => EdgeLabelFeedback::Suppressed,
            };
        }
    }
    /// Publish every slot, including explicit suppression of empty native callbacks.
    /// Prefix sums keep each edge contiguous even if the host interleaves its labels.
    pub fn finalize(&mut self, scratch: &mut EdgeLabelPassScratch, frame_hits: &mut FrameHits) {
        self.attach_label_rect = None;
        scratch.ranges.clear();
        scratch.knockouts.clear();
        for (i, &(edge, slot)) in self.slots.iter().enumerate() {
            if let Some(EdgeLabelFeedback::Visible { visual, hit }) = self.feedback.get(i).copied()
            {
                frame_hits.push_label_with_hit(edge, slot, Some(visual), Some(hit));
                scratch.ranges.entry(edge).or_default().end += 1;
                if self.target == Some((edge, slot)) {
                    self.attach_label_rect = Some(visual);
                }
            } else {
                frame_hits.push_label(edge, slot, None);
            }
        }
        let mut start = 0;
        for range in scratch.ranges.values_mut() {
            let count = range.end;
            *range = start..start;
            start += count;
        }
        scratch.knockouts.resize(start, ViewRect::default());
        for (&(edge, _), feedback) in self.slots.iter().zip(&self.feedback) {
            if let EdgeLabelFeedback::Visible { visual, .. } = *feedback {
                let range = scratch
                    .ranges
                    .get_mut(&edge)
                    .expect("counted visible label");
                scratch.knockouts[range.end] = visual;
                range.end += 1;
            }
        }
    }
}
