use crate::{
    CanvasPoint, CanvasView, EdgeFacts, EdgeId, EdgeLabelDragPreview, EdgeLabelPlacement,
    GraphChange, GraphPolicy, GraphSource, PointerSample,
};

use super::{CanvasController, InteractionMode, edge_effectively_visible};

#[derive(Debug, Clone)]
pub(super) struct LabelDragState {
    edge: EdgeId,
    label_index: usize,
    initial_label: crate::EdgeLabel,
    offset: CanvasPoint,
    centered: bool,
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
        visual_center: Option<CanvasPoint>,
    ) {
        if !self.profile.scene.draggable_edge_labels || !self.is_idle() {
            return;
        }
        let Some(facts) = source.edge(edge) else {
            return;
        };
        if !source.policy().edge_label_draggable(&facts) || !edge_effectively_visible(view, &facts)
        {
            return;
        }
        let Some((text, placement)) = facts.label_at(label_index) else {
            return;
        };
        let Some(start) = sample.view_pos.to_canvas_point(view.viewport()) else {
            return;
        };
        let Some(center) = visual_center.filter(|p| p.is_finite()).or_else(|| {
            view.preview_snapshot()
                .1
                .edges
                .get(&edge)
                .map_or_else(|| view.edge_route(edge), Option::as_ref)
                .and_then(|r| r.label_anchors.iter().nth(label_index))
                .map(|a| a.point)
        }) else {
            return;
        };
        let state = LabelDragState {
            offset: center - start,
            centered: false,
            initial_label: crate::EdgeLabel::new(text).with_placement(placement),
            edge,
            label_index,
            preview: None,
        };
        self.mode = InteractionMode::PendingLabelDrag {
            start_view: sample.view_pos,
            state,
        };
        self.track_pointer(sample, view);
    }

    pub(crate) fn is_dragging_edge_label(&self) -> bool {
        matches!(self.mode, InteractionMode::DraggingEdgeLabel(_))
    }

    pub(crate) fn is_pending_edge_label(&self) -> bool {
        matches!(self.mode, InteractionMode::PendingLabelDrag { .. })
    }
}

impl LabelDragState {
    pub(super) fn label_facts<'a, S: GraphSource + ?Sized>(
        &self,
        source: &'a S,
        view: &CanvasView,
        policy: &GraphPolicy,
    ) -> Option<EdgeFacts<'a>> {
        source.edge(self.edge).filter(|facts| {
            policy.edge_label_draggable(facts)
                && edge_effectively_visible(view, facts)
                && facts.label_at(self.label_index)
                    == Some((&self.initial_label.text, self.initial_label.placement))
        })
    }

    pub(super) fn update<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        canvas_pos: CanvasPoint,
        alt: bool,
        policy: &GraphPolicy,
        live: Option<&crate::view::LiveGeometry>,
    ) {
        let canvas_pos = canvas_pos + self.offset;
        self.preview = self.label_facts(source, view, policy).and_then(|_| {
            let projection = live.and_then(|g| g.edges.get(&self.edge)).map_or_else(
                || view.project_point_on_edge(source, self.edge, canvas_pos),
                |route| route.as_ref()?.flattened.project_point(canvas_pos),
            )?;
            let normal = CanvasPoint::new(-projection.tangent.y, projection.tangent.x);
            let delta = canvas_pos - projection.point;
            let offset = delta.x * normal.x + delta.y * normal.y;
            self.centered = !alt
                && offset.abs() * view.viewport().zoom <= if self.centered { 15. } else { 10. };
            let normal_offset = if self.centered { 0.0 } else { offset };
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
