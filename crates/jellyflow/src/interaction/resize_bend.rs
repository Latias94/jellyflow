use crate::geometry::CanvasRect;
use crate::ids::{EdgeId, NodeId};
use crate::input::{CanvasEffects, PointerSample};
use crate::model::{AxisSize, NodeSizing, normalized_origin};
use crate::policy::GraphPolicy;
use crate::store::GraphSource;
use crate::view::{CanvasView, SelectionMode};

use super::{
    BendState, CanvasController, CanvasEvent, ChangeOrigin, InteractionMode, ResizeHandle,
    ResizeState, edge_effectively_visible,
};

impl CanvasController {
    /// Starts an interactive midpoint bend drag on an `Orthogonal` or `SmoothStep` edge.
    pub fn on_edge_bend_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        edge_id: EdgeId,
        sample: PointerSample,
        policy: &GraphPolicy,
    ) -> CanvasEffects {
        if policy.is_read_only() {
            return self.reject_read_only();
        }
        let pos = sample.view_pos;
        let Some(edge) = source.edge(edge_id) else {
            return self.idle_output();
        };
        if !edge_effectively_visible(view, &edge)
            || !policy.edge_bendable(&edge)
            || !edge.route.supports_bend_handle()
            || view.has_active_derived_route(edge_id)
        {
            return self.idle_output();
        }
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let mut events = Vec::new();
        if policy.edge_selectable(&edge) && !view.selection.edges.contains(&edge_id) {
            view.selection.select_edge(edge_id, SelectionMode::Replace);
            events.push(CanvasEvent::SelectionChanged {
                selection: view.selection.clone(),
                origin: ChangeOrigin::User,
            });
        }
        let handle_pos = view
            .resolve_edge_with_route(source, &edge, edge.route)
            .map(|route| route.geometry_midpoint)
            .or_else(|| edge.route.center())
            .unwrap_or(start_canvas);
        self.clear_hover();
        self.mode = InteractionMode::PendingBend {
            start_view: pos,
            state: BendState {
                edge: edge_id,
                initial_route: edge.route,
                current_route: edge.route,
                handle_pos,
                start_canvas,
            },
        };
        self.track_pointer(sample, view);
        CanvasEffects {
            events,
            cursor: Some(self.cursor_hint()),
            redraw: true,
            ..CanvasEffects::default()
        }
    }

    /// Starts an interactive node resize from any of the 8 corner or edge handles.
    pub fn on_resize_handle_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        handle: ResizeHandle,
        sample: PointerSample,
        policy: &GraphPolicy,
    ) -> CanvasEffects {
        if policy.is_read_only() {
            return self.reject_read_only();
        }
        let pos = sample.view_pos;
        let Some(facts) = source.node(node) else {
            return self.idle_output();
        };
        if !view.can_resize_node(policy, &facts)
            || !view.is_node_effectively_visible(node)
            || view.is_container_collapsed(node)
        {
            return self.idle_output();
        }
        let Some(initial_rect) = view.node_rect(source, node) else {
            return self.idle_output();
        };
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let mut events = Vec::new();
        if policy.node_selectable(&facts) && !view.selection.nodes.contains(&node) {
            view.selection.select_node(node, SelectionMode::Replace);
            events.push(CanvasEvent::SelectionChanged {
                selection: view.selection.clone(),
                origin: ChangeOrigin::User,
            });
        }
        view.bring_to_front(node);
        self.clear_hover();
        let initial_view_anchor = view.view_resting_pos(node).unwrap_or(facts.pos);
        self.mode = InteractionMode::PendingResize {
            start_view: pos,
            state: ResizeState {
                node,
                handle,
                start_canvas,
                initial_rect,
                initial_sizing: facts.sizing,
                initial_origin: normalized_origin(facts.origin),
                initial_doc_pos: facts.pos,
                initial_view_anchor,
                current_rect: initial_rect,
                current_pos: initial_view_anchor,
                current_sizing: facts.sizing,
                guides: Vec::new(),
                fitted_containers: Default::default(),
                fit_scratch: None,
                snap_candidates: Vec::new(),
            },
        };
        self.track_pointer(sample, view);
        CanvasEffects {
            events,
            cursor: Some(self.cursor_hint()),
            redraw: true,
            ..CanvasEffects::default()
        }
    }
}

pub(super) fn compute_resized_sizing(
    initial: NodeSizing,
    before: CanvasRect,
    rect: CanvasRect,
) -> NodeSizing {
    NodeSizing {
        width: if rect.size.width != before.size.width {
            AxisSize::fixed(rect.size.width)
        } else {
            initial.width
        },
        height: if rect.size.height != before.size.height {
            AxisSize::fixed(rect.size.height)
        } else {
            initial.height
        },
        ..initial
    }
}

impl super::BendState {
    pub(super) fn valid<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
        policy: &GraphPolicy,
    ) -> bool {
        source.edge(self.edge).is_some_and(|edge| {
            !edge.hidden
                && edge.route == self.initial_route
                && edge.route.supports_bend_handle()
                && policy.edge_bendable(&edge)
                && edge_effectively_visible(view, &edge)
                && !view.has_active_derived_route(self.edge)
        })
    }
}
