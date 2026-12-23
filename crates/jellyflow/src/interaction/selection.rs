use std::collections::BTreeSet;

use crate::geometry::{CanvasPoint, CanvasRect};
use crate::ids::{EdgeId, NodeId};
use crate::input::{CanvasEffects, PointerSample};
use crate::policy::GraphPolicy;
use crate::scene::HitTarget;
use crate::store::GraphSource;
use crate::view::{CanvasView, Selection, SelectionMode};

use super::{CanvasController, CanvasPressAction, InteractionMode, edge_effectively_visible};

impl CanvasController {
    /// Starts a canvas gesture from the interaction target already resolved by the engine.
    #[allow(clippy::too_many_arguments)]
    pub fn on_canvas_pointer_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &mut CanvasView,
        sample: PointerSample,
        action: CanvasPressAction,
        selection_mode: SelectionMode,
        policy: &GraphPolicy,
        target: HitTarget,
    ) -> CanvasEffects {
        if action == CanvasPressAction::CutEdges && policy.is_read_only() {
            return self.reject_read_only();
        }
        if action == CanvasPressAction::SelectOrMarquee && self.is_connecting() {
            return self.cancel();
        }
        let pos = sample.view_pos;
        let Some(start_canvas) = pos.to_canvas_point(view.viewport) else {
            return self.idle_output();
        };
        let container = match target {
            HitTarget::Node(id)
                if source
                    .node(id)
                    .is_some_and(|node| node.is_container || node.z_index < 0) =>
            {
                Some(id)
            }
            _ => None,
        };
        let replaced = !self.is_idle();
        let had_hover = self.clear_hover();
        self.mode = match action {
            CanvasPressAction::Pan => InteractionMode::Panning {
                last_view: pos,
                samples: super::PanSamples::new(sample),
            },
            CanvasPressAction::Lasso => InteractionMode::PendingLasso {
                start_view: pos,
                start_canvas,
                selection_mode,
                baseline: view.selection.clone(),
                container,
            },
            CanvasPressAction::CutEdges => {
                let mut hit_edges = BTreeSet::new();
                if let HitTarget::Edge(id) = target
                    && !view.is_edge_proxied(id)
                    && source.edge(id).is_some_and(|edge| {
                        edge_effectively_visible(view, &edge) && policy.edge_deletable(&edge)
                    })
                {
                    hit_edges.insert(id);
                }
                InteractionMode::CuttingEdges {
                    polyline: vec![start_canvas],
                    hit_branches: if let HitTarget::StructuralBranch(id) = target {
                        BTreeSet::from([id])
                    } else {
                        BTreeSet::new()
                    },
                    hit_edges,
                }
            }
            CanvasPressAction::SelectOrMarquee => InteractionMode::PendingMarquee {
                start_view: pos,
                start_canvas,
                selection_mode,
                baseline: view.selection.clone(),
                container,
            },
        };
        self.track_pointer(sample, view);
        CanvasEffects {
            redraw: had_hover || replaced || action == CanvasPressAction::CutEdges,
            needs_tick: self.auto_pan_active(view, sample),
            ..self.idle_output()
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_marquee_selection<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    start: CanvasPoint,
    current: CanvasPoint,
    mode: SelectionMode,
    baseline: &Selection,
    live: Option<&crate::view::LiveGeometry>,
) {
    if let Some(rect) = CanvasRect::from_points(start, current) {
        select_region(source, view, policy, rect, None, mode, baseline, live);
    }
}

pub(super) fn apply_lasso_selection<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    polygon: &[CanvasPoint],
    mode: SelectionMode,
    baseline: &Selection,
    live: Option<&crate::view::LiveGeometry>,
) {
    if polygon.len() >= 3
        && let Some(rect) = polygon_bounds(polygon)
    {
        select_region(
            source,
            view,
            policy,
            rect,
            Some(polygon),
            mode,
            baseline,
            live,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn select_region<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    rect: CanvasRect,
    polygon: Option<&[CanvasPoint]>,
    mode: SelectionMode,
    baseline: &Selection,
    live: Option<&crate::view::LiveGeometry>,
) {
    let nodes = live.map(|g| &g.nodes);
    let hulls = live.map(|g| &g.hulls);
    let hit_nodes = view
        .live_nodes_in_rect(rect, nodes, hulls)
        .into_iter()
        .filter(|&id| {
            let Some(n) = source.node(id) else {
                return false;
            };
            if let Some(hull) = hulls.map_or_else(|| view.container_hull(id), |h| h.get(id)) {
                let corners = [
                    rect.origin,
                    CanvasPoint::new(rect.right(), rect.origin.y),
                    CanvasPoint::new(rect.right(), rect.bottom()),
                    CanvasPoint::new(rect.origin.x, rect.bottom()),
                ];
                let region = polygon.unwrap_or(&corners);
                // A gesture entirely inside a backdrop selects its contents only.
                let hull_hits = policy.node_selectable(&n)
                    && (point_in_polygon(hull.top_right_anchor(), region)
                        || view.hull_crosses_region(hull, region));
                if hull_hits || !view.is_projected_only_hull(id) {
                    return hull_hits;
                }
            }
            let Some(bounds) = nodes
                .and_then(|m| m.get(&id))
                .copied()
                .unwrap_or_else(|| view.node_rect(source, id))
            else {
                return false;
            };
            policy.node_selectable(&n)
                && !((n.is_container || n.z_index < 0) && bounds.contains_rect(rect))
                && polygon.is_none_or(|p| bounds.center().is_some_and(|c| point_in_polygon(c, p)))
        })
        .collect();
    view.resolve_dirty_edges_in_rect(source, rect);
    let inside = |point| polygon.is_none_or(|p| point_in_polygon(point, p));
    let hit_edges = view
        .live_edges_in_rect(source, rect, live.map(|g| &g.edges), Some(&inside))
        .into_iter()
        .filter(|&id| source.edge(id).is_some_and(|e| policy.edge_selectable(&e)))
        .collect();
    let routes = live.map(|g| &g.structural);
    let branches = view
        .structural_candidates(rect, routes)
        .into_iter()
        .filter(|&id| {
            routes
                .and_then(|m| m.get(&id))
                .map_or_else(|| view.structural_route(id), Option::as_ref)
                .is_some_and(|r| {
                    if polygon.is_some() {
                        inside(r.path.label.point)
                    } else {
                        crate::view::branch_touches_rect(&r.flattened, &r.curves, rect)
                    }
                })
        })
        .collect();
    apply_hit_selection(view, hit_nodes, hit_edges, branches, mode, baseline);
}

fn apply_hit_selection(
    view: &mut CanvasView,
    hit_nodes: BTreeSet<NodeId>,
    hit_edges: BTreeSet<EdgeId>,
    branches: BTreeSet<NodeId>,
    mode: SelectionMode,
    baseline: &Selection,
) {
    match mode {
        SelectionMode::Replace => {
            view.selection.nodes = hit_nodes;
            view.selection.edges = hit_edges;
            view.selection.structural_branches = branches;
        }
        SelectionMode::Add => {
            view.selection = baseline.clone();
            view.selection.nodes.extend(hit_nodes);
            view.selection.edges.extend(hit_edges);
            view.selection.structural_branches.extend(branches);
        }
        SelectionMode::Toggle => {
            view.selection = baseline.clone();
            for child in branches {
                view.selection.select_structural_branch(child, mode);
            }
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

/// Deleting a branch connector and detaching the child share a single undo boundary.
#[allow(clippy::too_many_arguments)]
pub(super) fn delete_selection<S: GraphSource + ?Sized>(
    batch: &mut crate::ChangeBatch,
    source: &S,
    view: &CanvasView,
    nodes: Vec<NodeId>,
    edges: Vec<crate::EdgeId>,
    branches: &BTreeSet<NodeId>,
    detach_explicit: bool,
    effects: &mut CanvasEffects,
) {
    use crate::{BranchSide, CanvasEvent, EdgeKind, GraphChange};
    let mut detach: BTreeSet<_> = branches
        .iter()
        .copied()
        .filter(|&id| view.structural_route(id).is_some())
        .collect();
    if detach_explicit {
        for &id in &edges {
            if let Some(edge) = source.edge(id)
                && edge.kind == EdgeKind::Structural
                && source
                    .node(edge.target)
                    .is_some_and(|n| n.branch_parent == Some(edge.source))
            {
                detach.insert(edge.target);
            }
        }
    }
    let deleted: rustc_hash::FxHashSet<_> = nodes.iter().copied().collect();
    detach.retain(|id| !deleted.contains(id));
    if !detach.is_empty() {
        let mut roots: Vec<_> = view
            .branch_children(None)
            .iter()
            .copied()
            .filter(|id| !deleted.contains(id))
            .collect();
        let mut order = roots
            .last()
            .and_then(|&id| source.node(id))
            .map_or(-10, |n| n.sibling_order);
        let mut normalize = false;
        for &node in &detach {
            normalize |= order.checked_add(10).is_none();
            order = order.saturating_add(10);
            batch.changes.push(GraphChange::ReparentBranch {
                node,
                parent: None,
                sibling_order: order,
                side: Some(BranchSide::Auto),
            });
            roots.push(node);
        }
        if normalize {
            batch.changes.push(GraphChange::ReorderSiblings {
                parent: None,
                ordered_nodes: roots,
            });
        }
        effects.events.push(CanvasEvent::BranchesDetached {
            nodes: detach.into_iter().collect(),
        });
    }
    if !nodes.is_empty() || !edges.is_empty() {
        batch.changes.push(GraphChange::Delete { nodes, edges });
    }
}
