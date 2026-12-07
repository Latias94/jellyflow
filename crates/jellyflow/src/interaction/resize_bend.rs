use crate::geometry::{CanvasRect, ViewPoint};
use crate::ids::{EdgeId, NodeId};
use crate::model::{AxisSize, NodeSizing, normalized_origin};
use crate::policy::GraphPolicy;
use crate::store::GraphSource;
use crate::view::{CanvasView, SelectionMode};

use super::{
    CanvasController, CanvasEvent, ChangeOrigin, EdgeBendPreview, InteractionMode,
    InteractionOutput, NodeResizePreview, ResizeHandle, edge_effectively_visible,
};

impl CanvasController {
    #[must_use]
    pub fn resizing_node(&self) -> Option<NodeResizePreview> {
        match &self.mode {
            InteractionMode::ResizingNode {
                node,
                current_rect,
                current_pos,
                current_sizing,
                ..
            } => Some(NodeResizePreview {
                node: *node,
                rect: *current_rect,
                pos: *current_pos,
                sizing: *current_sizing,
            }),
            _ => None,
        }
    }

    #[must_use]
    pub fn bending_edge(&self) -> Option<EdgeBendPreview> {
        match &self.mode {
            InteractionMode::BendingEdge {
                edge,
                current_route,
                handle_pos,
                ..
            } => Some(EdgeBendPreview {
                edge: *edge,
                route: *current_route,
                handle_pos: *handle_pos,
            }),
            _ => None,
        }
    }

    /// Starts an interactive midpoint bend drag on an `Orthogonal` or `SmoothStep` edge.
    pub fn on_edge_bend_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        edge_id: EdgeId,
        pos: ViewPoint,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let Some(edge) = source.edge(edge_id) else {
            return self.idle_output();
        };
        if !edge_effectively_visible(view, &edge) || !edge.route.supports_bend_handle() {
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
            .map(|route| route.path.label.point)
            .or_else(|| edge.route.center())
            .unwrap_or(start_canvas);
        self.set_hover(None, None, None);
        self.mode = InteractionMode::BendingEdge {
            edge: edge_id,
            initial_route: edge.route,
            current_route: edge.route,
            current_view: pos,
            handle_pos,
            base_topology_rev: source.revisions().map(|r| r.topology),
        };
        InteractionOutput {
            events,
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }

    /// Starts an interactive node resize from any of the 8 corner or edge handles.
    pub fn on_resize_handle_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        handle: ResizeHandle,
        pos: ViewPoint,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let Some(facts) = source.node(node) else {
            return self.idle_output();
        };
        if !policy.node_resizable(&facts) {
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
        self.set_hover(None, None, None);
        self.mode = InteractionMode::ResizingNode {
            node,
            handle,
            start_canvas,
            current_view: pos,
            initial_rect,
            initial_sizing: facts.sizing,
            initial_origin: normalized_origin(facts.origin),
            initial_pos: facts.pos,
            current_rect: initial_rect,
            current_pos: facts.pos,
            current_sizing: facts.sizing,
            guides: Vec::new(),
            base_topology_rev: source.revisions().map(|r| r.topology),
        };
        InteractionOutput {
            events,
            cursor: self.cursor_hint(),
            needs_redraw: true,
            ..InteractionOutput::default()
        }
    }
}

pub(super) fn compute_resized_sizing(
    initial: NodeSizing,
    handle: ResizeHandle,
    rect: CanvasRect,
) -> NodeSizing {
    NodeSizing {
        width: if handle.moves_horizontal() {
            AxisSize::fixed(rect.size.width)
        } else {
            initial.width
        },
        height: if handle.moves_vertical() {
            AxisSize::fixed(rect.size.height)
        } else {
            initial.height
        },
    }
}
