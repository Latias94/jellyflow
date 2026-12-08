use std::collections::BTreeSet;

use crate::geometry::{CanvasPoint, CanvasRect, ViewPoint};
use crate::ids::{EdgeId, NodeId};
use crate::policy::GraphPolicy;
use crate::store::GraphSource;
use crate::view::{CanvasView, Selection, SelectionMode};

use super::{
    CanvasController, CanvasEvent, CanvasPressAction, ChangeOrigin, InteractionMode,
    InteractionOutput, edge_effectively_visible,
};

impl CanvasController {
    /// Selects and raises `node` without starting a drag gesture.
    pub fn select_node_only<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        node: NodeId,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        let mut needs_redraw = !self.is_idle();
        self.mode = InteractionMode::Idle;
        let Some(facts) = source.node(node) else {
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw,
                ..InteractionOutput::default()
            };
        };
        let mut events = Vec::new();
        if policy.node_selectable(&facts) && view.is_node_effectively_visible(node) {
            let before = view.selection.clone();
            view.selection.select_node(node, selection_mode);
            if view.selection != before {
                needs_redraw = true;
                events.push(CanvasEvent::SelectionChanged {
                    selection: view.selection.clone(),
                    origin: ChangeOrigin::User,
                });
            }
            if view.bring_to_front(node) {
                needs_redraw = true;
            }
        }
        InteractionOutput {
            events,
            cursor: self.cursor_hint(),
            needs_redraw,
            ..InteractionOutput::default()
        }
    }

    /// Handles pointer press on empty canvas background.
    pub fn on_canvas_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        pos: ViewPoint,
        action: CanvasPressAction,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
    ) -> InteractionOutput {
        if matches!(self.mode, InteractionMode::Connecting { .. }) {
            self.mode = InteractionMode::Idle;
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }

        if action == CanvasPressAction::Pan {
            if !pos.is_finite() {
                return self.idle_output();
            }
            let had_hover = self.set_hover(None, None, None);
            self.mode = InteractionMode::Panning { last_view: pos };
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: had_hover,
                ..InteractionOutput::default()
            };
        }

        if action == CanvasPressAction::Lasso {
            let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
                return self.idle_output();
            };
            let had_hover = self.set_hover(None, None, None);
            self.mode = InteractionMode::PendingLasso {
                start_view: pos,
                start_canvas,
                selection_mode,
                baseline: view.selection.clone(),
            };
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: had_hover,
                ..InteractionOutput::default()
            };
        }

        if action == CanvasPressAction::CutEdges {
            let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
                return self.idle_output();
            };
            self.set_hover(None, None, None);
            let mut hit_edges = BTreeSet::new();
            if let Some(eid) = view.pick_edge(source, pos, self.config.edge_pick_radius_px * 0.5)
                && !view.is_edge_proxied(eid)
                && source.edge(eid).is_some_and(|e| {
                    edge_effectively_visible(view, &e) && policy.edge_deletable(&e)
                })
            {
                hit_edges.insert(eid);
            }
            self.mode = InteractionMode::CuttingEdges {
                current_view: pos,
                polyline: vec![start_canvas],
                hit_edges,
                base_topology_rev: source.revisions().map(|r| r.topology),
            };
            return InteractionOutput {
                cursor: self.cursor_hint(),
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }

        if let Some(edge_id) = view.pick_edge(source, pos, self.config.edge_pick_radius_px)
            && let Some(edge) = source.edge(edge_id)
            && edge_effectively_visible(view, &edge)
            && policy.edge_selectable(&edge)
        {
            let before = view.selection.clone();
            view.selection.select_edge(edge_id, selection_mode);
            self.mode = InteractionMode::Idle;
            let mut events = vec![CanvasEvent::EdgeClicked {
                edge: edge_id,
                view_pos: pos,
            }];
            if view.selection != before {
                events.push(CanvasEvent::SelectionChanged {
                    selection: view.selection.clone(),
                    origin: ChangeOrigin::User,
                });
            }
            return InteractionOutput {
                events,
                cursor: self.cursor_hint(),
                needs_redraw: true,
                ..InteractionOutput::default()
            };
        }

        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let baseline = view.selection.clone();
        let had_hover = self.set_hover(None, None, None);
        self.mode = InteractionMode::PendingMarquee {
            start_view: pos,
            start_canvas,
            selection_mode,
            baseline,
        };
        InteractionOutput {
            cursor: self.cursor_hint(),
            needs_redraw: had_hover,
            ..InteractionOutput::default()
        }
    }
}

pub(super) fn apply_marquee_selection<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    start: CanvasPoint,
    current: CanvasPoint,
    mode: SelectionMode,
    baseline: &Selection,
) {
    let Some(rect) = CanvasRect::from_points(start, current) else {
        return;
    };
    let hit_nodes: BTreeSet<NodeId> = view
        .nodes_in_rect(source, rect)
        .into_iter()
        .filter(|&id| {
            source.node(id).is_some_and(|n| {
                if !policy.node_selectable(&n) {
                    return false;
                }
                // A marquee dragged wholly inside a container/backdrop frame selects cards inside
                // it rather than accidentally capturing the enclosing frame itself.
                if (n.is_container || n.z_index < 0)
                    && view
                        .node_rect(source, id)
                        .is_some_and(|nr| nr.contains_rect(rect))
                {
                    return false;
                }
                true
            })
        })
        .collect();
    let hit_edges: BTreeSet<EdgeId> = view
        .edges_in_rect(source, rect)
        .into_iter()
        .filter(|&id| source.edge(id).is_some_and(|e| policy.edge_selectable(&e)))
        .collect();
    apply_hit_selection(view, hit_nodes, hit_edges, mode, baseline);
}

pub(super) fn apply_lasso_selection<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    polygon: &[CanvasPoint],
    mode: SelectionMode,
    baseline: &Selection,
) {
    if polygon.len() < 3 {
        return;
    }
    let Some(bounds) = polygon_bounds(polygon) else {
        return;
    };
    let hit_nodes: BTreeSet<NodeId> = view
        .nodes_in_rect(source, bounds)
        .into_iter()
        .filter(|&id| {
            source.node(id).is_some_and(|n| policy.node_selectable(&n))
                && view
                    .node_rect(source, id)
                    .and_then(CanvasRect::center)
                    .is_some_and(|c| point_in_polygon(c, polygon))
        })
        .collect();
    let hit_edges: BTreeSet<EdgeId> = view
        .edges_in_rect(source, bounds)
        .into_iter()
        .filter(|&id| {
            source.edge(id).is_some_and(|e| policy.edge_selectable(&e))
                && view
                    .edge_route(id)
                    .is_some_and(|r| point_in_polygon(r.path.label.point, polygon))
        })
        .collect();
    apply_hit_selection(view, hit_nodes, hit_edges, mode, baseline);
}

fn apply_hit_selection(
    view: &mut CanvasView,
    hit_nodes: BTreeSet<NodeId>,
    hit_edges: BTreeSet<EdgeId>,
    mode: SelectionMode,
    baseline: &Selection,
) {
    match mode {
        SelectionMode::Replace => {
            view.selection.nodes = hit_nodes;
            view.selection.edges = hit_edges;
        }
        SelectionMode::Add => {
            view.selection = baseline.clone();
            view.selection.nodes.extend(hit_nodes);
            view.selection.edges.extend(hit_edges);
        }
        SelectionMode::Toggle => {
            view.selection = baseline.clone();
            for id in hit_nodes {
                if !view.selection.nodes.remove(&id) {
                    view.selection.nodes.insert(id);
                }
            }
            for id in hit_edges {
                if !view.selection.edges.remove(&id) {
                    view.selection.edges.insert(id);
                }
            }
        }
    }
}

fn polygon_bounds(points: &[CanvasPoint]) -> Option<CanvasRect> {
    let first = *points.first()?;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);
    for &p in points {
        if !p.is_finite() {
            return None;
        }
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    CanvasRect::from_points(
        CanvasPoint::new(min_x, min_y),
        CanvasPoint::new(max_x, max_y),
    )
}

fn point_in_polygon(point: CanvasPoint, polygon: &[CanvasPoint]) -> bool {
    if polygon.len() < 3 || !point.is_finite() {
        return false;
    }
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for i in 0..polygon.len() {
        let pi = polygon[i];
        let pj = polygon[j];
        let crosses_y = (pi.y > point.y) != (pj.y > point.y);
        if crosses_y {
            let denom = pj.y - pi.y;
            if denom.abs() > f32::EPSILON {
                let x_intersect = (pj.x - pi.x) * (point.y - pi.y) / denom + pi.x;
                if point.x < x_intersect {
                    inside = !inside;
                }
            }
        }
        j = i;
    }
    inside
}
