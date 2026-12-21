use crate::{
    CanvasPoint, CanvasView, EdgeFacts, EdgeId, EdgeLabelDragPreview, EdgeLabelPlacement,
    GraphChange, GraphPolicy, GraphSource, PointerSample,
};

use super::{CanvasController, InteractionMode, edge_effectively_visible};

#[derive(Debug, Clone, Copy)]
pub(super) struct LabelDragState {
    edge: EdgeId,
    label_index: usize,
    pub preview: Option<EdgeLabelDragPreview>,
}

impl CanvasController {
    pub(crate) fn arm_edge_label_drag<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        edge: EdgeId,
        label_index: usize,
        sample: PointerSample,
    ) {
        if !self.profile.scene.draggable_edge_labels || !self.is_idle() {
            return;
        }
        let state = LabelDragState {
            edge,
            label_index,
            preview: None,
        };
        if state.label_facts(source, view, &source.policy()).is_some() {
            self.mode = InteractionMode::PendingLabelDrag {
                start_view: sample.view_pos,
                state,
            };
            self.track_pointer(sample, view);
        }
    }

    pub(crate) fn is_dragging_edge_label(&self) -> bool {
        matches!(self.mode, InteractionMode::DraggingEdgeLabel(_))
    }

    pub(crate) fn is_pending_edge_label(&self) -> bool {
        matches!(self.mode, InteractionMode::PendingLabelDrag { .. })
    }
}

impl LabelDragState {
    fn label_facts<'a, S: GraphSource + ?Sized>(
        self,
        source: &'a S,
        view: &CanvasView,
        policy: &GraphPolicy,
    ) -> Option<EdgeFacts<'a>> {
        source.edge(self.edge).filter(|facts| {
            policy.edge_label_draggable(facts)
                && edge_effectively_visible(view, facts)
                && facts.label_at(self.label_index).is_some()
        })
    }

    pub(super) fn update<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        canvas_pos: CanvasPoint,
        alt: bool,
        policy: &GraphPolicy,
    ) {
        self.preview = self.label_facts(source, view, policy).and_then(|_| {
            let projection = view.project_point_on_edge(source, self.edge, canvas_pos)?;
            let normal = CanvasPoint::new(-projection.tangent.y, projection.tangent.x);
            let delta = canvas_pos - projection.point;
            let offset = delta.x * normal.x + delta.y * normal.y;
            let normal_offset = if !alt && offset.abs() <= 10.0 / view.viewport().zoom {
                0.0
            } else {
                offset
            };
            let placement = EdgeLabelPlacement::AlongPath {
                progress: projection.progress,
                normal_offset,
                tangent_offset: 0.0,
            };
            let point = projection.point + normal.scale(normal_offset);
            (placement.is_valid() && point.is_finite()).then_some(EdgeLabelDragPreview::new(
                self.edge,
                self.label_index,
                placement,
                point,
            ))
        });
    }

    pub(super) fn finish<S: GraphSource + ?Sized>(
        self,
        source: &S,
        view: &CanvasView,
        policy: &GraphPolicy,
    ) -> Option<GraphChange> {
        let preview = self.preview?;
        let facts = self.label_facts(source, view, policy)?;
        if self.label_index == 0 {
            return Some(GraphChange::SetEdgeLabelPlacement {
                edge: self.edge,
                placement: preview.placement,
            });
        }
        let mut labels = facts.extra_labels.into_owned();
        labels.get_mut(self.label_index - 1)?.placement = preview.placement;
        Some(GraphChange::SetEdgeExtraLabels {
            edge: self.edge,
            labels,
        })
    }
}
