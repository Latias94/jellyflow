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
                    tip: Default::default(),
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

#[derive(Debug, Clone, Default)]
pub(super) struct SelectionScratch {
    polygon: PolygonIndex,
    node_candidates: Vec<NodeId>,
    edge_candidates: Vec<EdgeId>,
    hit_nodes: Vec<NodeId>,
    hit_edges: Vec<EdgeId>,
    hit_branches: Vec<NodeId>,
    next_nodes: Vec<NodeId>,
    next_edges: Vec<EdgeId>,
    next_branches: Vec<NodeId>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_marquee_selection<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    start: CanvasPoint,
    current: CanvasPoint,
    settings: crate::InteractionSettings,
    mode: SelectionMode,
    baseline: &Selection,
    live: Option<&crate::view::LiveGeometry>,
    scratch: &mut SelectionScratch,
) -> bool {
    if let Some(rect) = CanvasRect::from_points(start, current) {
        select_region(
            source,
            view,
            policy,
            rect,
            None,
            settings.marquee_selection_mode.contains(start.x, current.x),
            settings.marquee_select_edges,
            mode,
            baseline,
            live,
            scratch,
        )
    } else {
        false
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_lasso_selection<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    polygon: &[CanvasPoint],
    mode: SelectionMode,
    baseline: &Selection,
    live: Option<&crate::view::LiveGeometry>,
    scratch: &mut SelectionScratch,
) -> bool {
    if polygon.len() >= 3
        && let Some(rect) = polygon_bounds(polygon)
    {
        select_region(
            source,
            view,
            policy,
            rect,
            Some(polygon),
            false,
            true,
            mode,
            baseline,
            live,
            scratch,
        )
    } else {
        false
    }
}

#[allow(clippy::too_many_arguments)]
fn select_region<S: GraphSource + ?Sized>(
    source: &S,
    view: &mut CanvasView,
    policy: &GraphPolicy,
    rect: CanvasRect,
    polygon: Option<&[CanvasPoint]>,
    contains: bool,
    select_edges: bool,
    mode: SelectionMode,
    baseline: &Selection,
    live: Option<&crate::view::LiveGeometry>,
    scratch: &mut SelectionScratch,
) -> bool {
    if let Some(points) = polygon {
        scratch.polygon.rebuild(points);
    }
    let nodes = live.map(|g| &g.nodes);
    let hulls = live.map(|g| &g.hulls);
    view.live_nodes_in_rect_into(rect, nodes, hulls, &mut scratch.node_candidates);
    scratch.hit_nodes.clear();
    for &id in &scratch.node_candidates {
        let Some(n) = source.node(id) else {
            continue;
        };
        let projected_only = view.is_projected_only_hull(id);
        let mut resolved_bounds = None;
        if projected_only {
            let bounds = nodes
                .and_then(|m| m.get(&id))
                .copied()
                .unwrap_or_else(|| view.node_rect(source, id));
            if let Some(bounds) = bounds
                && (n.is_container || n.z_index < 0)
                && bounds.contains_rect(rect)
            {
                continue;
            }
            resolved_bounds = Some(bounds);
        }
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
                && (!contains || rect.contains_rect(hull.bounds()))
                && (scratch.polygon.contains(hull.top_right_anchor(), region)
                    || view.hull_crosses_region(hull, region));
            if hull_hits || !projected_only {
                if hull_hits {
                    scratch.hit_nodes.push(id);
                }
                continue;
            }
        }
        let Some(bounds) = resolved_bounds.unwrap_or_else(|| {
            nodes
                .and_then(|m| m.get(&id))
                .copied()
                .unwrap_or_else(|| view.node_rect(source, id))
        }) else {
            continue;
        };
        if policy.node_selectable(&n)
            && (if contains {
                rect.contains_rect(bounds)
            } else {
                bounds.intersects(rect)
            })
            && !((n.is_container || n.z_index < 0) && bounds.contains_rect(rect))
            && polygon.is_none_or(|p| {
                bounds
                    .center()
                    .is_some_and(|c| scratch.polygon.contains(c, p))
            })
        {
            scratch.hit_nodes.push(id);
        }
    }
    if !select_edges {
        scratch.hit_edges.clear();
        scratch.hit_branches.clear();
        return apply_hit_selection(view, scratch, mode, baseline);
    }
    let inside = |point| polygon.is_none_or(|p| scratch.polygon.contains(point, p));
    view.live_edges_in_rect_into(
        source,
        rect,
        live.map(|g| &g.edges),
        Some(&inside),
        &mut scratch.edge_candidates,
    );
    scratch.hit_edges.clear();
    for &id in &scratch.edge_candidates {
        if source.edge(id).is_some_and(|e| policy.edge_selectable(&e)) {
            scratch.hit_edges.push(id);
        }
    }
    let routes = live.map(|g| &g.structural);
    scratch.hit_branches.clear();
    view.visit_structural_candidates(rect, routes, |id| {
        if policy.structural_branch_selectable()
            && routes
                .and_then(|m| m.get(&id))
                .map_or_else(|| view.structural_route(id), Option::as_ref)
                .is_some_and(|r| {
                    if polygon.is_some() {
                        inside(r.path.label.point)
                    } else {
                        crate::view::branch_touches_rect(&r.flattened, &r.curves, rect)
                    }
                })
        {
            scratch.hit_branches.push(id);
        }
    });
    apply_hit_selection(view, scratch, mode, baseline)
}

fn apply_hit_selection(
    view: &mut CanvasView,
    scratch: &mut SelectionScratch,
    mode: SelectionMode,
    baseline: &Selection,
) -> bool {
    let (target_nodes, target_edges, target_branches): (&[NodeId], &[EdgeId], &[NodeId]) =
        match mode {
            SelectionMode::Replace => (
                &scratch.hit_nodes,
                &scratch.hit_edges,
                &scratch.hit_branches,
            ),
            SelectionMode::Add => {
                merge_union(&baseline.nodes, &scratch.hit_nodes, &mut scratch.next_nodes);
                merge_union(&baseline.edges, &scratch.hit_edges, &mut scratch.next_edges);
                merge_union(
                    &baseline.structural_branches,
                    &scratch.hit_branches,
                    &mut scratch.next_branches,
                );
                (
                    &scratch.next_nodes,
                    &scratch.next_edges,
                    &scratch.next_branches,
                )
            }
            SelectionMode::Toggle => {
                merge_xor(&baseline.nodes, &scratch.hit_nodes, &mut scratch.next_nodes);
                merge_xor(&baseline.edges, &scratch.hit_edges, &mut scratch.next_edges);
                merge_xor(
                    &baseline.structural_branches,
                    &scratch.hit_branches,
                    &mut scratch.next_branches,
                );
                (
                    &scratch.next_nodes,
                    &scratch.next_edges,
                    &scratch.next_branches,
                )
            }
        };
    if eq_set_slice(&view.selection.nodes, target_nodes)
        && eq_set_slice(&view.selection.edges, target_edges)
        && eq_set_slice(&view.selection.structural_branches, target_branches)
    {
        return false;
    }
    replace_set_from_slice(&mut view.selection.nodes, target_nodes);
    replace_set_from_slice(&mut view.selection.edges, target_edges);
    replace_set_from_slice(&mut view.selection.structural_branches, target_branches);
    true
}

fn eq_set_slice<T: Eq>(set: &BTreeSet<T>, sorted: &[T]) -> bool {
    set.len() == sorted.len() && set.iter().eq(sorted.iter())
}

fn replace_set_from_slice<T: Copy + Ord>(set: &mut BTreeSet<T>, sorted: &[T]) {
    if eq_set_slice(set, sorted) {
        return;
    }
    set.retain(|item| sorted.binary_search(item).is_ok());
    for &item in sorted {
        set.insert(item);
    }
}

fn merge_union<T: Copy + Ord>(baseline: &BTreeSet<T>, hits: &[T], out: &mut Vec<T>) {
    out.clear();
    let mut base = baseline.iter().copied().peekable();
    let mut hit = hits.iter().copied().peekable();
    loop {
        match (base.peek().copied(), hit.peek().copied()) {
            (Some(b), Some(h)) => match b.cmp(&h) {
                std::cmp::Ordering::Less => {
                    out.push(b);
                    base.next();
                }
                std::cmp::Ordering::Greater => {
                    out.push(h);
                    hit.next();
                }
                std::cmp::Ordering::Equal => {
                    out.push(b);
                    base.next();
                    hit.next();
                }
            },
            (Some(b), None) => {
                out.push(b);
                base.next();
            }
            (None, Some(h)) => {
                out.push(h);
                hit.next();
            }
            (None, None) => break,
        }
    }
}

fn merge_xor<T: Copy + Ord>(baseline: &BTreeSet<T>, hits: &[T], out: &mut Vec<T>) {
    out.clear();
    let mut base = baseline.iter().copied().peekable();
    let mut hit = hits.iter().copied().peekable();
    loop {
        match (base.peek().copied(), hit.peek().copied()) {
            (Some(b), Some(h)) => match b.cmp(&h) {
                std::cmp::Ordering::Less => {
                    out.push(b);
                    base.next();
                }
                std::cmp::Ordering::Greater => {
                    out.push(h);
                    hit.next();
                }
                std::cmp::Ordering::Equal => {
                    base.next();
                    hit.next();
                }
            },
            (Some(b), None) => {
                out.push(b);
                base.next();
            }
            (None, Some(h)) => {
                out.push(h);
                hit.next();
            }
            (None, None) => break,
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
        if crosses_ray(point, pi, pj) {
            inside = !inside;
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

/// Group polygon segments by vertical range once per sample. Each parity query
/// visits only edges whose range overlaps the query row.
#[derive(Debug, Clone, Default)]
struct PolygonIndex {
    bins: Vec<Vec<usize>>,
    top: f32,
    scale: f32,
}
impl PolygonIndex {
    fn row(&self, y: f32) -> usize {
        (((y - self.top) * self.scale) as usize).min(self.bins.len() - 1)
    }
    fn rebuild(&mut self, points: &[CanvasPoint]) {
        if points.len() < 32 {
            return;
        }
        let Some(bounds) = polygon_bounds(points) else {
            return;
        };
        let rows = (points.len() as f32).sqrt().ceil().min(128.) as usize;
        self.bins.resize_with(rows, Vec::new);
        for bin in &mut self.bins {
            bin.clear();
        }
        self.top = bounds.top();
        self.scale = rows as f32 / bounds.size.height.max(f32::EPSILON);
        for (i, p) in points.iter().enumerate() {
            let j = if i == 0 { points.len() - 1 } else { i - 1 };
            let a = self.row(p.y);
            let b = self.row(points[j].y);
            for row in &mut self.bins[a.min(b)..=a.max(b)] {
                row.push(i);
            }
        }
    }
    fn contains(&self, point: CanvasPoint, points: &[CanvasPoint]) -> bool {
        if points.len() < 32 {
            return point_in_polygon(point, points);
        }
        if !point.is_finite() {
            return false;
        }
        let mut inside = false;
        for &i in &self.bins[self.row(point.y)] {
            let a = points[i];
            let b = points[if i == 0 { points.len() - 1 } else { i - 1 }];
            if crosses_ray(point, a, b) {
                inside = !inside;
            }
        }
        inside
    }
}
fn crosses_ray(point: CanvasPoint, a: CanvasPoint, b: CanvasPoint) -> bool {
    (a.y > point.y) != (b.y > point.y)
        && (b.y - a.y).abs() > f32::EPSILON
        && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
}

#[test]
fn indexed_parity_matches_scalar_at_vertices_and_between_rows() {
    let polygon: Vec<_> = (0..2048)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::TAU / 2048.;
            CanvasPoint::new(300. * angle.cos(), 200. * angle.sin())
        })
        .collect();
    let mut index = PolygonIndex::default();
    index.rebuild(&polygon);
    assert!(index.bins.iter().all(|row| row.len() < polygon.len() / 2));
    for &p in polygon.iter().step_by(13) {
        for x in [p.x, 0., 299., -301.] {
            let q = CanvasPoint::new(x, p.y);
            assert_eq!(index.contains(q, &polygon), point_in_polygon(q, &polygon));
        }
    }
}
